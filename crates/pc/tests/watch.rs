#![allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]

mod common;

use std::fs;
use std::sync::mpsc;
use std::time::Duration;

use common::Disk;

#[test]
fn says_once_that_something_changed() {
    let disk = Disk::new();
    let (sender, told) = mpsc::channel();
    let folders = [disk.films.clone(), disk.temp.path().join("not there")];
    let watcher = pc::watch(&folders, move || sender.send(()).unwrap()).unwrap();
    let soon = Duration::from_secs(6);
    let silence = Duration::from_millis(3500);

    // Reading is not a change, nor are files that are not about videos.
    let mut index = disk.open();
    disk.scan(&mut index);
    fs::write(disk.films.join("notes.txt"), "x").unwrap();
    fs::write(disk.films.join(".partial"), "x").unwrap();
    assert!(told.recv_timeout(silence).is_err());

    // A new folder with several files is one change.
    fs::create_dir(disk.films.join("Sintel (2010)")).unwrap();
    for name in ["Sintel (2010).mkv", "Sintel (2010).srt", "poster.jpg"] {
        fs::write(disk.films.join("Sintel (2010)").join(name), "x").unwrap();
    }
    told.recv_timeout(soon).unwrap();
    assert!(told.recv_timeout(silence).is_err());

    // The new folder is watched too.
    fs::remove_file(disk.films.join("Sintel (2010)/Sintel (2010).mkv")).unwrap();
    told.recv_timeout(soon).unwrap();

    drop(watcher);
    fs::write(disk.films.join("late.mkv"), "x").unwrap();
    assert!(told.recv_timeout(silence).is_err());
}
