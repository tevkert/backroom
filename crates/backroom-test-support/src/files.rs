//! Fixture files that tests share: across the threads of one test binary (`cargo test`) and
//! across test processes running at once (`cargo nextest`).

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Writes each `(path below base, text)` unless the file already holds that text. Each write goes
/// to a temporary file of its own (the process id and a counter) and is renamed over the target,
/// so a reader never sees a partial file and no writer renames another's temporary file away.
pub fn shared_files(base: &Path, files: &[(&str, &str)]) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for (rel, text) in files {
        let path = base.join(rel);
        if std::fs::read(&path).ok().as_deref() == Some(text.as_bytes()) {
            continue;
        }
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let temporary = path.with_extension(format!("{}.{n}.tmp", std::process::id()));
        std::fs::write(&temporary, text).expect("write");
        std::fs::rename(&temporary, &path).expect("rename");
    }
}

#[cfg(test)]
mod tests {
    use super::shared_files;
    use std::sync::{Arc, Barrier};

    /// Eight threads writing the same missing files at once all succeed and leave the files whole,
    /// with no temporary file behind. With one temporary name per process, one thread's rename
    /// takes the file another thread is about to rename.
    #[test]
    fn threads_share_the_files() {
        let root = std::env::temp_dir().join(format!("backroom-shared-files-{}", std::process::id()));
        for round in 0..20 {
            let base = root.join(round.to_string());
            let _ = std::fs::remove_dir_all(&base);
            let barrier = Arc::new(Barrier::new(8));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let (base, barrier) = (base.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        shared_files(&base, &[("a/x.txt", "x\n"), ("a/b/kit.js", "export const k = 1\n")]);
                    })
                })
                .collect();
            for thread in threads {
                thread.join().expect("a writer panicked");
            }
            assert_eq!(std::fs::read_to_string(base.join("a/x.txt")).unwrap(), "x\n");
            assert_eq!(
                std::fs::read_to_string(base.join("a/b/kit.js")).unwrap(),
                "export const k = 1\n"
            );
            let left: Vec<_> = std::fs::read_dir(base.join("a/b"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name.to_string_lossy().ends_with(".tmp"))
                .collect();
            assert!(left.is_empty(), "temporary files left: {left:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
