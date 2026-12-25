//! The adapter's policies, exercised against a tempdir standing in for `/`.
//!
//! `tests/nixos.rs` calls the same methods on whatever machine runs the
//! suite, so on Debian CI its loops run zero times and the decisions the
//! source comments argue over - which absence is an answer, which failure
//! is an error - went unchecked. A [`Host`] rooted in a tempdir runs them
//! anywhere, against real `canonicalize`/`read_link`/`read_dir` semantics.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use masys_domain::declarative::{DeclarativeService, HomeMode, InputSource, ProfileKind};
use masys_domain::platform::Ownership;
use masys_domain::service::{PackageService, PlatformService};
use masys_platform_nixos::{Host, NixosPlatform};

static UNIQUE: AtomicU32 = AtomicU32::new(0);

/// A directory standing in for `/`, unique per test and removed on drop.
struct Root(PathBuf);

impl Root {
    fn new(label: &str) -> Root {
        let path = std::env::temp_dir().join(format!(
            "masys-host-{label}-{}-{}",
            std::process::id(),
            UNIQUE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Root(path)
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let path = self.at(rel);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn file(&self, rel: &str, content: &str) {
        let path = self.at(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// A symlink at `rel` pointing at `target` - a path under this root,
    /// written absolutely, which is what the real system's links look like
    /// and what `canonicalize` hands back unchanged.
    fn link(&self, rel: &str, target: &Path) {
        let path = self.at(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(target, path).unwrap();
    }

    fn platform(&self) -> NixosPlatform {
        NixosPlatform::at(Host::at(&self.0))
    }

    fn platform_with(&self, host: Host) -> NixosPlatform {
        NixosPlatform::at(host)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `nix/store/<name>` as a real directory, with `kernel` and `initrd`
/// links inside it when asked for.
fn system(root: &Root, name: &str, kernel: Option<&str>, initrd: Option<&str>) -> PathBuf {
    let dir = root.dir(&format!("nix/store/{name}"));
    if let Some(kernel) = kernel {
        root.link(&format!("nix/store/{name}/kernel"), &root.at(kernel));
    }
    if let Some(initrd) = initrd {
        root.link(&format!("nix/store/{name}/initrd"), &root.at(initrd));
    }
    dir
}

// ---- reboot -------------------------------------------------------------

#[test]
fn a_host_with_no_booted_system_has_no_reboot_state() {
    let root = Root::new("no-booted");
    root.dir("run");

    assert_eq!(root.platform().reboot().unwrap(), None);
    assert_eq!(root.platform().pending_reboot().unwrap(), None);
}

#[test]
fn the_same_booted_and_current_system_means_nothing_to_reboot_for() {
    let root = Root::new("same");
    let sys = system(&root, "aaa-nixos-system", None, None);
    root.link("run/booted-system", &sys);
    root.link("run/current-system", &sys);

    assert_eq!(root.platform().reboot().unwrap(), None);
}

#[test]
fn a_moved_kernel_is_reported_and_an_unmoved_initrd_is_not() {
    let root = Root::new("kernel");
    let booted = system(
        &root,
        "aaa-nixos-system",
        Some("nix/store/k1/bzImage"),
        Some("nix/store/i1/initrd"),
    );
    let current = system(
        &root,
        "bbb-nixos-system",
        Some("nix/store/k2/bzImage"),
        Some("nix/store/i1/initrd"),
    );
    root.link("run/booted-system", &booted);
    root.link("run/current-system", &current);

    let state = root.platform().reboot().unwrap().expect("a difference");

    assert!(state.kernel_changed);
    assert!(!state.initrd_changed);
    assert!(root.platform().pending_reboot().unwrap().is_some());
}

/// An unread link must err toward "reboot now", not toward "this can
/// wait": here neither system carries a `kernel` link at all.
#[test]
fn an_unreadable_kernel_link_counts_as_changed() {
    let root = Root::new("unread");
    let booted = system(&root, "aaa-nixos-system", None, Some("nix/store/i1/initrd"));
    let current = system(&root, "bbb-nixos-system", None, Some("nix/store/i1/initrd"));
    root.link("run/booted-system", &booted);
    root.link("run/current-system", &current);

    let state = root.platform().reboot().unwrap().expect("a difference");

    assert!(state.kernel_changed, "no readable link is not 'unchanged'");
    assert!(!state.initrd_changed);
}

/// A failure that is not absence must not become "no reboot needed".
#[test]
fn a_refused_read_of_the_booted_system_is_an_error_not_an_absence() {
    let root = Root::new("loop");
    root.dir("run");
    // `canonicalize` fails with ELOOP, which is not NotFound.
    symlink(root.at("run/booted-system"), root.at("run/booted-system")).unwrap();

    assert!(root.platform().reboot().is_err());
    assert!(root.platform().pending_reboot().is_err());
}

// ---- profiles -----------------------------------------------------------

fn generations(root: &Root, dir: &str, prefix: &str, ids: &[u64]) {
    for id in ids {
        let store = root.dir(&format!("nix/store/{prefix}-{id}"));
        root.link(&format!("{dir}/{prefix}-{id}-link"), &store);
    }
    let last = ids.last().expect("at least one generation");
    root.link(
        &format!("{dir}/{prefix}"),
        &root.at(&format!("{dir}/{prefix}-{last}-link")),
    );
}

#[test]
fn the_booted_generation_is_marked_and_a_missing_booted_system_is_not_fatal() {
    let root = Root::new("booted");
    generations(&root, "nix/var/nix/profiles", "system", &[1, 2, 3]);
    root.link("run/booted-system", &root.at("nix/store/system-2"));

    let profiles = root.platform().profiles().unwrap();
    let system = profiles
        .iter()
        .find(|p| p.kind == ProfileKind::System)
        .unwrap();
    let booted: Vec<u64> = system
        .generations
        .iter()
        .filter(|g| g.booted)
        .map(|g| g.id)
        .collect();
    assert_eq!(booted, vec![2]);

    // Same host, no booted-system link: the list survives, unflagged.
    fs::remove_file(root.at("run/booted-system")).unwrap();
    let profiles = root.platform().profiles().unwrap();
    let system = profiles
        .iter()
        .find(|p| p.kind == ProfileKind::System)
        .unwrap();
    assert_eq!(system.generations.len(), 3);
    assert!(system.generations.iter().all(|g| !g.booted));
}

/// The Home profile is read from `$HOME` and from nowhere else: with it
/// unset the tree below is not found, with it set it is.
///
/// What this does not pin is the regression the source comment describes -
/// an unset `HOME` probing a *relative* `.local/state/nix/profiles` under
/// the working directory. That only shows when the working directory holds
/// such a tree, and a test running beside others cannot change it.
#[test]
fn the_home_profile_needs_home_to_be_set() {
    let root = Root::new("home");
    generations(&root, "nix/var/nix/profiles", "system", &[1]);
    generations(&root, "srv/user/.local/state/nix/profiles", "profile", &[7]);

    let without = root.platform().profiles().unwrap();
    assert!(without.iter().all(|p| p.kind != ProfileKind::Home));

    let with = root.platform_with(Host::at(&root.0).with_var("HOME", "/srv/user"));
    let profiles = with.profiles().unwrap();
    let home = profiles
        .iter()
        .find(|p| p.kind == ProfileKind::Home)
        .expect("a home profile");
    assert_eq!(home.generations[0].id, 7);
}

/// A channels directory that exists and is empty is the ordinary flake
/// host; a section reading zero would send somebody looking for channels
/// the host does not use.
#[test]
fn an_empty_channels_directory_is_not_a_profile() {
    let root = Root::new("channels");
    generations(&root, "nix/var/nix/profiles", "system", &[1]);
    root.dir("nix/var/nix/profiles/per-user/root");

    let profiles = root.platform().profiles().unwrap();

    assert!(profiles.iter().all(|p| p.kind != ProfileKind::Channels));
}

// ---- home-manager mode --------------------------------------------------

#[test]
fn an_unset_path_is_an_error_because_nothing_was_looked_for() {
    let root = Root::new("nopath");
    assert!(root.platform().home_mode().is_err());
}

#[test]
fn a_generated_home_manager_unit_means_module_mode() {
    let root = Root::new("module");
    root.file("etc/systemd/system/home-manager-alice.service", "");
    let platform = root.platform_with(Host::at(&root.0).with_var("PATH", ""));

    assert_eq!(platform.home_mode().unwrap(), HomeMode::Module);
}

#[test]
fn a_home_manager_binary_on_path_means_standalone_and_its_absence_means_absent() {
    let root = Root::new("standalone");
    root.dir("etc");
    root.file("usr/local/bin/home-manager", "");
    root.dir("usr/bin");

    let found = root.platform_with(Host::at(&root.0).with_var("PATH", "/usr/bin:/usr/local/bin"));
    assert_eq!(found.home_mode().unwrap(), HomeMode::Standalone);

    let missing = root.platform_with(Host::at(&root.0).with_var("PATH", "/usr/bin"));
    assert_eq!(missing.home_mode().unwrap(), HomeMode::Absent);
}

/// An empty `PATH` component reads as the working directory to a shell,
/// but a binary there is not evidence of an install.
#[test]
fn an_empty_path_component_is_not_searched() {
    let root = Root::new("emptycomp");
    root.dir("etc");
    let platform = root.platform_with(Host::at(&root.0).with_var("PATH", ":"));

    assert_eq!(platform.home_mode().unwrap(), HomeMode::Absent);
}

// ---- GC -----------------------------------------------------------------

#[test]
fn the_gc_retention_is_lifted_out_of_the_script_the_unit_runs() {
    let root = Root::new("gc");
    root.file(
        "etc/systemd/system/nix-gc.service",
        "[Service]\nExecStart=/nix/store/xxx-nix-gc-start\n",
    );
    root.file(
        "nix/store/xxx-nix-gc-start",
        "#!/bin/sh\nexec nix-collect-garbage --delete-older-than 30d\n",
    );

    assert_eq!(
        root.platform().gc_retention().unwrap(),
        Some("30d".to_string())
    );
}

#[test]
fn no_gc_unit_or_no_script_is_no_policy_rather_than_an_error() {
    let root = Root::new("nogc");
    assert_eq!(root.platform().gc_retention().unwrap(), None);

    root.file(
        "etc/systemd/system/nix-gc.service",
        "[Service]\nExecStart=/nix/store/gone-nix-gc-start\n",
    );
    assert_eq!(root.platform().gc_retention().unwrap(), None);
}

#[test]
fn gc_roots_counts_entries_and_a_missing_directory_is_zero() {
    let root = Root::new("roots");
    assert_eq!(root.platform().gc_roots().unwrap(), 0);

    for name in ["a", "b", "c"] {
        root.file(&format!("nix/var/nix/gcroots/auto/{name}"), "");
    }
    assert_eq!(root.platform().gc_roots().unwrap(), 3);
}

// ---- running nixpkgs revision ------------------------------------------

#[test]
fn the_running_revision_comes_from_the_nixos_version_script() {
    let root = Root::new("rev");
    assert_eq!(root.platform().running_nixpkgs_rev().unwrap(), None);

    root.file(
        "run/current-system/sw/bin/nixos-version",
        r#"echo '{"nixpkgsRevision":"e72e4f299401a3689d4b3d5fc6496b11db7064eb"}'"#,
    );
    assert_eq!(
        root.platform().running_nixpkgs_rev().unwrap(),
        Some("e72e4f299401a3689d4b3d5fc6496b11db7064eb".to_string())
    );
}

/// A system built outside a git checkout leaves `@revision@` unexpanded;
/// handing that back as a revision would report drift against everything.
#[test]
fn an_unexpanded_revision_placeholder_is_no_revision() {
    let root = Root::new("placeholder");
    root.file(
        "run/current-system/sw/bin/nixos-version",
        r#"echo '{"nixpkgsRevision":"@revision@"}'"#,
    );

    assert_eq!(root.platform().running_nixpkgs_rev().unwrap(), None);
}

// ---- inputs -------------------------------------------------------------

const LOCK: &str = r#"{"nodes":{"root":{"inputs":{"nixpkgs":"nixpkgs"}},
"nixpkgs":{"locked":{"lastModified":1,"owner":"NixOS","repo":"nixpkgs","rev":"abcd","type":"github"}}},
"root":"root","version":7}"#;

#[test]
fn a_flake_lock_is_found_under_etc_nixos_and_nh_flake_wins_over_it() {
    let root = Root::new("lock");
    root.file("etc/nixos/flake.lock", LOCK);

    let found = root.platform().inputs().unwrap().expect("a lock");
    assert!(matches!(found.source, InputSource::Flake { .. }));
    assert_eq!(found.inputs.len(), 1);

    root.file(
        "srv/cfg/flake.lock",
        r#"{"nodes":{"root":{}},"root":"root","version":7}"#,
    );
    let overridden = root.platform_with(Host::at(&root.0).with_var("NH_FLAKE", "/srv/cfg#host"));
    let found = overridden.inputs().unwrap().expect("a lock");
    assert!(found.inputs.is_empty(), "NH_FLAKE's lock, not /etc/nixos's");
}

#[test]
fn no_lock_and_no_channels_means_no_inputs() {
    let root = Root::new("nolock");
    assert_eq!(root.platform().inputs().unwrap(), None);
}

// ---- ownership and packages --------------------------------------------

#[test]
fn a_unit_that_resolves_into_the_store_is_declarative_and_a_hand_placed_one_is_not() {
    let root = Root::new("owner");
    root.file("nix/store/hhh-unit-sshd/sshd.service", "");
    root.link(
        "etc/systemd/system/sshd.service",
        &root.at("nix/store/hhh-unit-sshd/sshd.service"),
    );
    root.file("etc/systemd/system/mine.service", "");

    assert!(matches!(
        root.platform().unit_ownership("sshd.service").unwrap(),
        Ownership::Declarative { .. }
    ));
    assert_eq!(
        root.platform().unit_ownership("mine.service").unwrap(),
        Ownership::Imperative
    );
}

#[test]
fn packages_come_from_the_store_targets_of_the_system_path() {
    let root = Root::new("packages");
    root.file(
        "nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-2.12/bin/hello",
        "",
    );
    root.link(
        "run/current-system/sw/bin/hello",
        &root.at("nix/store/0123456789abcdfghijklmnpqrsvwxyz-hello-2.12/bin/hello"),
    );
    // Outside the store: not a package this can name.
    root.file("opt/tool", "");
    root.link("run/current-system/sw/bin/tool", &root.at("opt/tool"));
    // Dangling: provides nothing, and must not fail the list.
    root.link(
        "run/current-system/sw/bin/ghost",
        &root.at("nix/store/gone/bin/ghost"),
    );

    let packages = root.platform().packages().unwrap();

    let names: Vec<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, vec!["hello"]);
    assert_eq!(packages[0].version, "2.12");
}
