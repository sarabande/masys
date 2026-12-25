//! The walker, against real directories.
//!
//! Real trees rather than a filesystem double: the whole point of this
//! crate is what `read_dir` and `stat` actually do - block accounting,
//! hardlinks, permission walls, mount boundaries - and a fake would be a
//! restatement of what this code already assumes.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use masys_domain::scan::{DirScanner, ScanProgress};
use masys_scan::{RayonScanner, ScanState, walk};

static UNIQUE: AtomicU32 = AtomicU32::new(0);

/// A temp directory that removes itself.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Tree {
        let path = std::env::temp_dir().join(format!(
            "masys-scan-{}-{}",
            std::process::id(),
            UNIQUE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("a temp tree");
        Tree(path)
    }

    fn dir(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(&path).expect("a directory");
        path
    }

    /// `rel`, with its parent directories created. Shared by `file` and
    /// `symlink`, which differ only in what they put at the path.
    fn ensure_parent(&self, rel: &str) -> PathBuf {
        let path = self.0.join(rel);
        fs::create_dir_all(path.parent().expect("a parent")).expect("a parent directory");
        path
    }

    /// A file of `bytes` zeroes. Written rather than sparse, so it
    /// occupies the blocks the walker is counting.
    fn file(&self, rel: &str, bytes: usize) {
        fs::write(self.ensure_parent(rel), vec![0u8; bytes]).expect("a file");
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// A symlink at `rel`, pointing at `target`.
    fn symlink(&self, rel: &str, target: &Path) {
        std::os::unix::fs::symlink(target, self.ensure_parent(rel)).expect("a symlink");
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        // The permission test leaves behind a directory nothing can
        // traverse, which `remove_dir_all` cannot get into either.
        if let Ok(entries) = fs::read_dir(&self.0) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata()
                    && meta.is_dir()
                {
                    let mut perms = meta.permissions();
                    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
                    let _ = fs::set_permissions(entry.path(), perms);
                }
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The size a directory was recorded as, if it was retained at all.
fn bytes_of(progress: &masys_domain::scan::ScanProgress, path: &Path) -> Option<u64> {
    progress
        .dirs
        .iter()
        .find(|d| d.path == path)
        .map(|d| d.bytes)
}

/// Polls a running scanner until it reports done, or panics rather than
/// hanging the suite if a tiny tree somehow never finishes.
fn poll_until_done(scanner: &RayonScanner) -> ScanProgress {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let progress = scanner.poll();
        if progress.done {
            return progress;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "a scan of a tiny tree must finish well within 10s"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// Block accounting, like `du`: the total is what the tree occupies, so
/// it is at least what was written and rounded up to whole blocks.
#[test]
fn a_tree_is_summed_from_its_files() {
    let tree = Tree::new();
    tree.file("a/one.bin", 40_000);
    tree.file("a/two.bin", 40_000);
    tree.file("b/three.bin", 20_000);

    let state = ScanState::new();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    let root = bytes_of(&progress, tree.path()).expect("the root was retained");
    assert!(root >= 100_000, "at least what was written: {root}");
    let a = bytes_of(&progress, &tree.0.join("a")).expect("a was retained");
    let b = bytes_of(&progress, &tree.0.join("b")).expect("b was retained");
    assert!(a > b, "a holds twice what b does: a={a} b={b}");
    assert!(
        root >= a + b,
        "the root holds both: root={root} a={a} b={b}"
    );
    assert!(progress.done, "a finished walk says so");
}

/// A directory occupies blocks itself, and `du` counts them. Ignoring
/// them understated a real tree by 34 MB - 7,716 directories at 4 KB
/// each - which is small in ratio and exactly the kind of quiet drift
/// that makes a number nobody can reconcile with `df`.
#[test]
fn a_directory_costs_its_own_blocks() {
    let tree = Tree::new();
    tree.dir("empty/one");
    tree.dir("empty/two");

    let state = ScanState::new();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    let empty = bytes_of(&progress, &tree.0.join("empty")).expect("retained");
    assert!(
        empty > 0,
        "three empty directories still occupy blocks: {empty}"
    );
}

/// The floor is what keeps the tree in kilobytes rather than the 70-100MB
/// a real filesystem's 575,847 directories would take. A folded child's
/// bytes still count in its parent - the total is the one thing that must
/// not change.
#[test]
fn a_directory_under_the_floor_folds_into_its_parent() {
    let tree = Tree::new();
    tree.file("big/large.bin", 200_000);
    tree.file("small/tiny.bin", 100);

    let unbounded = {
        let state = ScanState::new();
        walk(tree.path(), 0, &state);
        state.progress()
    };
    let bounded = {
        let state = ScanState::new();
        walk(tree.path(), 50_000, &state);
        state.progress()
    };

    assert!(
        bytes_of(&unbounded, &tree.0.join("small")).is_some(),
        "kept with no floor"
    );
    assert!(
        bytes_of(&bounded, &tree.0.join("small")).is_none(),
        "dropped under the floor"
    );
    assert!(
        bytes_of(&bounded, &tree.0.join("big")).is_some(),
        "the big one stays"
    );
    assert_eq!(
        bytes_of(&unbounded, tree.path()),
        bytes_of(&bounded, tree.path()),
        "the root's total is the same either way - folding hides a row, not bytes"
    );
}

/// A tree with nothing in it at all - no files, no subdirectories.
/// Distinct from `a_directory_costs_its_own_blocks`, whose "empty"
/// directories are still children walked under a populated root; here the
/// root itself has nothing under it.
#[test]
fn an_empty_tree_still_finishes_and_counts_only_its_own_blocks() {
    let tree = Tree::new();

    let state = ScanState::new();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    assert!(progress.done, "an empty tree still finishes");
    assert_eq!(progress.dirs_seen, 1, "just the root itself");
    let root = bytes_of(&progress, tree.path()).expect("the root was retained");
    assert!(root > 0, "the root directory still occupies its own blocks");
    assert_eq!(
        progress.counted_bytes, root,
        "with no files, the only thing counted is the root's own block cost"
    );
}

/// An unprivileged scan of `/` meets plenty of these. Counting them is
/// what explains a total that looks too small; aborting on them would
/// make the feature useless anywhere but a home directory.
#[test]
fn an_unreadable_directory_is_counted_rather_than_fatal() {
    let tree = Tree::new();
    tree.file("readable/file.bin", 30_000);
    let shut = tree.dir("shut");
    tree.file("shut/hidden.bin", 30_000);
    let mut perms = fs::metadata(&shut).expect("metadata").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o000);
    fs::set_permissions(&shut, perms).expect("chmod");

    let state = ScanState::new();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    assert_eq!(
        progress.unreadable, 1,
        "the shut directory was counted: {progress:?}"
    );
    assert!(
        bytes_of(&progress, &tree.0.join("readable")).is_some(),
        "the rest was still walked"
    );
    assert!(progress.done, "and the walk still finished");
    // Its contents are unreachable, but the directory itself still
    // occupies blocks and can still be stat'd - and `du` counts them.
    // Returning zero here left masys 36,864 bytes short of `du` over
    // /home/user, which is the whole of the remaining disagreement.
    let shut_bytes = bytes_of(&progress, &shut).expect("the shut directory is still a row");
    assert!(
        shut_bytes > 0,
        "an unreadable directory still costs its own blocks: {shut_bytes}"
    );
}

/// `du -x`, and not a nicety: this host has 26TB of NFS under `/mnt`, and
/// a scan that wandered in would take hours.
///
/// `/run` rather than `/`: it is a few megabytes and carries half a dozen
/// mounts of its own, so it proves the same thing in milliseconds. Walking
/// `/` for this took 17s, which is not a price a test suite should pay to
/// learn something a small tree already shows.
#[test]
fn a_walk_does_not_cross_a_mount_boundary() {
    let run = Path::new("/run");
    if !run.is_dir() {
        return;
    }
    let state = ScanState::new();
    walk(run, 0, &state);
    let progress = state.progress();

    // The mount *point* belongs to the parent filesystem and is fine to
    // record; anything beneath it is a different filesystem and is not.
    let crossed: Vec<&PathBuf> = progress
        .dirs
        .iter()
        .map(|d| &d.path)
        .filter(|p| p.starts_with("/run/user/1000/"))
        .collect();
    assert!(
        crossed.is_empty(),
        "the walk crossed into another filesystem: {crossed:?}"
    );
    assert!(progress.done);
}

/// A hardlinked file occupies its blocks once, and `du` counts it once.
/// `/nix/store` is built out of hardlinks, so double-counting would
/// overstate the largest tree on a NixOS host.
#[test]
fn a_hardlink_is_counted_once() {
    let tree = Tree::new();
    tree.file("one/file.bin", 80_000);
    fs::hard_link(tree.0.join("one/file.bin"), tree.0.join("one/link.bin")).expect("a hardlink");

    let state = ScanState::new();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    let one = bytes_of(&progress, &tree.0.join("one")).expect("retained");
    assert!(one < 160_000, "counted once, not twice: {one}");
}

/// `entry.metadata()` is `symlink_metadata` in disguise - it does not
/// traverse the link - so a symlink is never followed into a directory,
/// let alone one that cycles back on itself. Confirmed by breaking it:
/// following the link does not even hang - Linux's path-length limit
/// eventually breaks the cycle with `ENAMETOOLONG` - but by then it has
/// recursed hundreds of levels deep and overcounted the 50 KB tree as
/// 2.3 MB. Self-limiting is still wrong; this is what rules it out.
#[test]
fn a_symlinked_directory_is_never_followed_even_if_it_cycles() {
    let tree = Tree::new();
    tree.file("real/file.bin", 50_000);
    // Points back at the tree root: if this were ever traversed, the
    // walk would recurse into itself.
    tree.symlink("real/loop", tree.path());

    let state = ScanState::new();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    assert!(
        progress.done,
        "the walk terminates rather than looping forever"
    );
    let real = bytes_of(&progress, &tree.0.join("real")).expect("retained");
    // The symlink itself costs only its own small allocation. Were it
    // followed, `real` would also hold everything under the tree root -
    // itself included, without bound.
    assert!(
        real < 100_000,
        "the symlink was counted as itself, not walked into: {real}"
    );
}

/// `cancel` is checked at the top of `walk_dir`, before anything else -
/// so a state cancelled before `walk` ever runs must make the whole
/// thing a no-op. The one thing it must still do is report `done`: a
/// poller has no other signal that a cancelled scan is over.
#[test]
fn cancelling_before_the_walk_starts_makes_it_a_no_op_that_still_finishes() {
    let tree = Tree::new();
    tree.file("a/one.bin", 40_000);

    let state = ScanState::new();
    state.cancel();
    walk(tree.path(), 0, &state);
    let progress = state.progress();

    assert!(
        progress.done,
        "a cancelled walk still reports done, or a poller waits on it forever"
    );
    assert_eq!(
        progress.dirs_seen, 0,
        "cancelled before the first directory"
    );
    assert!(
        progress.dirs.is_empty(),
        "nothing retained from a walk that never ran: {:?}",
        progress.dirs
    );
    assert_eq!(progress.counted_bytes, 0, "nothing counted either");
    assert_eq!(
        progress.root,
        Some(tree.path().to_path_buf()),
        "the root is recorded before cancellation is ever checked"
    );
}

/// `RayonScanner` is the `DirScanner` a real machine gets - `walk` run on
/// its own pool thread, polled from whatever thread the caller is on. It
/// has no coverage anywhere in the workspace; this is the only test that
/// drives a scan through `start`/`poll` rather than calling `walk`
/// directly, so it is the only one that exercises the `Mutex<Arc<ScanState>>`
/// actually being written from the pool thread while read from this one.
#[test]
fn a_rayon_scanner_finishes_a_scan_started_on_its_pool() {
    let tree = Tree::new();
    tree.file("a/one.bin", 40_000);
    tree.file("b/two.bin", 40_000);

    let scanner = RayonScanner::new(0).expect("a thread pool");
    scanner.start(tree.path());
    let progress = poll_until_done(&scanner);

    assert_eq!(
        progress.root,
        Some(tree.path().to_path_buf()),
        "the root that was started"
    );
    // `counted_bytes` is unconditional, unlike `dirs` - which a 1MB
    // minimum floor (see `floor_for`) would otherwise drop this whole
    // tree beneath - so it is what proves the pool thread actually ran
    // the walk rather than `poll` just returning a fresh, empty state.
    assert!(
        progress.counted_bytes >= 80_000,
        "both files were counted on the pool thread: {}",
        progress.counted_bytes
    );
    assert_eq!(progress.dirs_seen, 3, "root, a, and b: {progress:?}");
}

/// "The old scan is cancelled and dropped rather than waited on... and
/// nothing that arrives late can reach the new state" - `start`'s own
/// doc comment. Calling `start` again is the one place `RayonScanner`
/// touches its `Mutex<Arc<ScanState>>` from the caller's thread while a
/// pool thread may still be writing through the *old* `Arc` - this is
/// the genuine concurrency risk in this file, not just a missing test.
#[test]
fn starting_a_new_scan_abandons_whatever_the_previous_one_already_found() {
    let first = Tree::new();
    first.file("stale/data.bin", 40_000);
    let second = Tree::new();
    second.file("fresh/data.bin", 40_000);

    let scanner = RayonScanner::new(0).expect("a thread pool");
    scanner.start(first.path());
    // No wait in between: the second `start` must win no matter how far
    // the first scan got, including "not at all" and "already done".
    scanner.start(second.path());
    let progress = poll_until_done(&scanner);

    assert_eq!(
        progress.root,
        Some(second.path().to_path_buf()),
        "the second scan's root, never the first's"
    );
    assert!(
        progress
            .dirs
            .iter()
            .all(|d| !d.path.starts_with(first.path())),
        "nothing from the abandoned scan leaked into the new state: {:?}",
        progress.dirs
    );
}
