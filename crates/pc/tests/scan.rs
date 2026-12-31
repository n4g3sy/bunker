#![allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]

mod common;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime};

use common::{Disk, says, write};
use pc::{Error, Index, Kind, Probe, Source, Work};

#[test]
fn videos_and_what_goes_with_them() {
    let disk = Disk::new();
    let sintel = disk.video("Sintel (2010)/Sintel (2010).mkv");
    disk.put("Sintel (2010)/Sintel (2010).fr.srt", "1");
    disk.put("Sintel (2010)/Subs/english.ass", "1");
    disk.put("Sintel (2010)/poster.jpg", "p");
    disk.put("Sintel (2010)/fanart.jpg", "f");
    disk.video("Sintel (2010)/Sintel (2010)-trailer.mkv");
    disk.video("Sintel (2010)/sample.mkv");
    disk.video("Sintel (2010)/Trailers/first.mp4");
    disk.video("Sintel (2010)/Extras/making of.mkv");
    disk.video("Sintel (2010)/.hidden.mkv");
    disk.video(".cache/Sintel.2010.mkv");
    disk.video("Tears.of.Steel.2012.1080p.mkv");
    disk.put("Tears.of.Steel.2012.1080p-poster.jpg", "p");
    disk.put("poster.jpg", "nobody's");
    disk.video("Big.Buck.Bunny.2008.mkv.part");
    disk.video("Cosmos.Laundromat.2015.mkv");
    disk.put("Cosmos.Laundromat.2015.mkv.aria2", "control");
    disk.put("Elephants.Dream.2006.mkv", "");
    disk.video("Night Harbour/Season 01/Night.Harbour.S01E01.mkv");
    disk.put("Night Harbour/Season 01/Night.Harbour.S01E01-thumb.jpg", "t");
    disk.video("Night Harbour/Season 01/02 - The Pier.mkv");
    disk.put("Night Harbour/poster.jpg", "p");
    disk.put("Night Harbour/season01-poster.jpg", "s");
    disk.video("Shorts/Big.Buck.Bunny.2008.avi");
    disk.video("VID_20261224_193012.mp4");
    disk.put("notes.txt", "not a video");

    let mut index = disk.open();
    let report = disk.scan(&mut index);
    assert!(report.missing.is_empty() && report.unreadable.is_empty() && report.unsettled.is_empty());
    let videos = disk.videos(&index);
    let found: Vec<(&str, String)> = videos.iter().map(|(p, v)| (p.as_str(), says(v))).collect();
    let expected = [
        ("Night Harbour/Season 01/02 - The Pier.mkv", "Night Harbour S1E2"),
        ("Night Harbour/Season 01/Night.Harbour.S01E01.mkv", "Night Harbour S1E1"),
        ("Shorts/Big.Buck.Bunny.2008.avi", "Big Buck Bunny (2008)"),
        ("Sintel (2010)/Sintel (2010).mkv", "Sintel (2010)"),
        ("Tears.of.Steel.2012.1080p.mkv", "Tears of Steel (2012)"),
        ("VID_20261224_193012.mp4", "?"),
    ];
    assert_eq!(found, expected.map(|(p, s)| (p, s.to_owned())));

    let video = &videos["Sintel (2010)/Sintel (2010).mkv"];
    assert_eq!(video.path, sintel);
    assert_eq!((video.size, video.minutes, video.absent), (5, Some(90.0), false));
    assert!(video.modified < video.added && video.added <= SystemTime::now());
    let folder = sintel.parent().unwrap();
    assert_eq!(video.subtitles, [folder.join("Sintel (2010).fr.srt"), folder.join("Subs/english.ass")]);
    assert_eq!(video.artwork.poster, Some(folder.join("poster.jpg")));
    assert_eq!(video.artwork.backdrop, Some(folder.join("fanart.jpg")));

    let loose = &videos["Tears.of.Steel.2012.1080p.mkv"];
    assert_eq!(loose.artwork.poster, Some(disk.films.join("Tears.of.Steel.2012.1080p-poster.jpg")));
    assert_eq!(videos["VID_20261224_193012.mp4"].artwork.poster, None);

    let series = disk.films.join("Night Harbour");
    let episode = &videos["Night Harbour/Season 01/Night.Harbour.S01E01.mkv"];
    assert_eq!(episode.artwork.poster, Some(series.join("season01-poster.jpg")));
    assert_eq!(episode.artwork.thumb, Some(series.join("Season 01/Night.Harbour.S01E01-thumb.jpg")));
}

#[test]
fn a_folder_of_films_may_be_called_shorts() {
    let disk = Disk::new();
    disk.video("Sintel.2010.mkv");
    disk.video("Other/Big.Buck.Bunny.2008.mkv");
    let mut index = disk.open();
    disk.scan(&mut index);
    assert_eq!(disk.videos(&index).len(), 2);
}

#[test]
fn nfo_files() {
    let disk = Disk::new();
    let film = "<movie><title>Sintel</title><year>2010</year><plot>A girl and a dragon.</plot>\
                <director>Colin Levy</director><runtime>15</runtime>\
                <uniqueid type=\"tmdb\">45745</uniqueid></movie>";
    disk.video("a/VID_1.mp4");
    disk.put("a/movie.nfo", film);
    disk.video("Night Harbour/Season 01/x.S01E03.mkv");
    disk.put("Night Harbour/tvshow.nfo", "<tvshow><title>Night Harbor</title><year>2015</year></tvshow>");
    let episode = "<episodedetails><title>The Tide</title><plot>Water.</plot><season>1</season><episode>3</episode></episodedetails>";
    disk.put("Night Harbour/Season 01/x.S01E03.nfo", episode);
    disk.video("b/unnamed.mkv");
    disk.put("b/unnamed.nfo", "https://www.themoviedb.org/movie/603");
    let mut index = disk.open();
    disk.scan(&mut index);
    let videos = disk.videos(&index);

    let identity = videos["a/VID_1.mp4"].identity.as_ref().unwrap();
    assert_eq!((identity.by, identity.work.tmdb, identity.work.runtime), (Source::Nfo, Some(45745), Some(15)));
    assert_eq!(identity.work.director, "Colin Levy");
    assert_eq!(identity.work.overview, "A girl and a dragon.");

    let identity = videos["Night Harbour/Season 01/x.S01E03.mkv"].identity.as_ref().unwrap();
    assert_eq!((identity.work.kind, identity.work.title.as_str()), (Kind::Series, "Night Harbor"));
    let e = identity.episode.as_ref().unwrap();
    assert_eq!((e.season, e.number, e.title.as_str(), e.overview.as_str()), (1, 3, "The Tide", "Water."));

    // Only an identifier: unknown until TMDB names it.
    assert_eq!(says(&videos["b/unnamed.mkv"]), "?");
    assert_eq!(index.lookups("en-US").len(), 3);

    // An NFO that changed is read again.
    disk.put("a/movie.nfo", "<movie><title>Sintel, again</title></movie>");
    disk.scan(&mut index);
    assert_eq!(says(&disk.videos(&index)["a/VID_1.mp4"]), "Sintel, again");
}

#[test]
fn hostile_nfo_files() {
    let disk = Disk::new();
    disk.video("a/Sintel.2010.mkv");
    disk.put("a/movie.nfo", &"<movie><title>".repeat(200_000));
    disk.video("b/Sintel.2010.mkv");
    symlink("/dev/zero", disk.films.join("b/movie.nfo")).unwrap();
    disk.video("c/Sintel.2010.mkv");
    let bomb = "<!DOCTYPE movie [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><movie><title>&e;</title></movie>";
    disk.put("c/movie.nfo", bomb);
    let mut index = disk.open();
    disk.scan(&mut index);
    let all: Vec<String> = index.videos().iter().map(says).collect();
    assert_eq!(all, ["Sintel (2010)"; 3]);
}

#[test]
fn unchanged_files_are_not_examined_again() {
    let disk = Disk::new();
    let film = disk.video("Sintel.2010.mkv");
    disk.video("Big.Buck.Bunny.2008.mkv");
    let mut index = disk.open();
    disk.scan(&mut index);
    assert_eq!(disk.probed(), 2);
    let added = disk.videos(&index)["Sintel.2010.mkv"].added;
    disk.scan(&mut index);
    let mut index = disk.open();
    disk.scan(&mut index);
    assert_eq!(disk.probed(), 0);

    disk.put("Sintel.2010.mkv", "a better copy");
    disk.scan(&mut index);
    assert_eq!(disk.probed(), 1);
    assert_eq!(disk.videos(&index)["Sintel.2010.mkv"].added, added);

    // Renamed: nothing to examine, and it was not just added.
    fs::rename(&film, disk.films.join("Sintel (2010).mkv")).unwrap();
    disk.scan(&mut index);
    assert_eq!(disk.probed(), 0);
    assert_eq!(disk.videos(&index)["Sintel (2010).mkv"].added, added);
}

#[test]
fn an_unplugged_folder_forgets_nothing() {
    let disk = Disk::new();
    let second = disk.temp.path().join("usb");
    write(&second.join("Sintel.2010.mkv"), "video");
    disk.video("Big.Buck.Bunny.2008.mkv");
    let gone = disk.video("Tears.of.Steel.2012.mkv");
    let folders = [disk.films.clone(), second.clone()];
    let mut index = disk.open();
    disk.scan_folders(&mut index, &folders);
    let usb = second.join("Sintel.2010.mkv");
    index.set_match(&usb, Work::typed(Kind::Film, "Mine", None)).unwrap();
    disk.probed();

    let away = disk.temp.path().join("away");
    fs::rename(&second, &away).unwrap();
    fs::remove_file(&gone).unwrap();
    let report = disk.scan_folders(&mut index, &folders);
    assert_eq!(report.missing, [second.as_path()]);
    let videos = disk.videos(&index);
    assert_eq!(videos.len(), 2, "a file deleted from a folder that is there is forgotten");
    let absent = &videos[usb.to_str().unwrap()];
    assert!(absent.absent && says(absent) == "Mine");

    // An empty mount point says the same.
    fs::create_dir(&second).unwrap();
    let mut index = disk.open();
    let report = disk.scan_folders(&mut index, &folders);
    assert_eq!(report.missing, [second.as_path()]);
    assert!(disk.videos(&index)[usb.to_str().unwrap()].absent);

    fs::remove_dir(&second).unwrap();
    fs::rename(&away, &second).unwrap();
    let report = disk.scan_folders(&mut index, &folders);
    assert!(report.missing.is_empty());
    let back = &disk.videos(&index)[usb.to_str().unwrap()];
    assert!(!back.absent && says(back) == "Mine");
    assert_eq!(disk.probed(), 0);

    // A folder the user no longer chooses is forgotten.
    disk.scan(&mut index);
    assert_eq!(index.videos().len(), 1);
}

#[test]
fn a_match_by_hand_stays_and_follows_its_file() {
    let disk = Disk::new();
    let file = disk.video("VID_20261224_193012.mp4");
    let mut index = disk.open();
    disk.scan(&mut index);
    assert_eq!(says(&index.videos()[0]), "?");

    assert!(matches!(index.set_match(&file, Work::typed(Kind::Film, "  ", None)), Err(Error::NoTitle)));
    index.set_match(&file, Work::typed(Kind::Film, "Christmas at home", None)).unwrap();
    disk.scan(&mut index);
    let video = &index.videos()[0];
    assert_eq!((says(video), video.identity.as_ref().unwrap().by), ("Christmas at home".into(), Source::Hand));
    assert!(index.lookups("en-US").is_empty(), "what was typed is not looked up");

    let moved = disk.films.join("family/christmas.mp4");
    fs::create_dir(disk.films.join("family")).unwrap();
    fs::rename(&file, &moved).unwrap();
    let mut index = disk.open();
    disk.scan(&mut index);
    assert_eq!(says(&disk.videos(&index)["family/christmas.mp4"]), "Christmas at home");

    index.remove_match(&moved).unwrap();
    assert_eq!(says(&index.videos()[0]), "?");
    assert_eq!(says(&disk.open().videos()[0]), "?");
}

#[test]
fn a_junk_index_keeps_the_matches() {
    let disk = Disk::new();
    let file = disk.video("VID_0001.mp4");
    let mut index = disk.open();
    disk.scan(&mut index);
    index.set_match(&file, Work::typed(Kind::Film, "Mine", Some(2026))).unwrap();

    for junk in ["not json", "{\"version\":99}", "\u{0}\u{0}"] {
        fs::write(&disk.index, junk).unwrap();
        let mut index = disk.open();
        assert!(index.videos().is_empty());
        disk.scan(&mut index);
        assert_eq!(says(&index.videos()[0]), "Mine (2026)");
    }

    // Matches that cannot be understood are set aside, never written over.
    let matches = disk.index.with_file_name("index.json.matches");
    fs::write(&matches, "{\"version\":99,\"matches\":\"precious\"}").unwrap();
    let mut index = disk.open();
    index.set_match(&file, Work::typed(Kind::Film, "New", None)).unwrap();
    let names = fs::read_dir(matches.parent().unwrap()).unwrap().map(|e| e.unwrap().path());
    let aside: Vec<PathBuf> = names.filter(|p| p.to_string_lossy().contains(".unreadable-")).collect();
    assert_eq!(aside.len(), 1);
    assert!(fs::read_to_string(&aside[0]).unwrap().contains("precious"));
}

#[test]
fn odd_names_links_and_locked_folders() {
    let disk = Disk::new();
    let odd = disk.films.join(OsStr::from_bytes(b"dir \xff")).join(OsStr::from_bytes(b"Sintel.2010.\xfe.mkv"));
    write(&odd, "video");
    disk.video("real/Big.Buck.Bunny.2008.mkv");
    symlink(&disk.films, disk.films.join("real/loop")).unwrap();
    symlink(disk.films.join("real"), disk.films.join("again")).unwrap();
    symlink(disk.temp.path().join("nowhere"), disk.films.join("broken")).unwrap();
    disk.video("locked/Tears.of.Steel.2012.mkv");

    let mut index = disk.open();
    disk.scan(&mut index);
    assert_eq!(index.videos().len(), 3, "each folder once, whatever leads to it");

    let locked = disk.films.join("locked");
    fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
    let root = fs::read_dir(&locked).is_ok();
    let report = disk.scan(&mut index);
    fs::set_permissions(&locked, Permissions::from_mode(0o755)).unwrap();
    if !root {
        assert_eq!(report.unreadable, [locked.as_path()]);
        assert!(disk.videos(&index)["locked/Tears.of.Steel.2012.mkv"].absent);
    }

    // The path comes back from the index byte for byte.
    let reopened = disk.open();
    assert!(reopened.videos().iter().any(|v| v.path == odd));
    disk.probed();
    let mut index = reopened;
    index.set_match(&odd, Work::typed(Kind::Film, "Odd", None)).unwrap();
    disk.scan(&mut index);
    assert_eq!(disk.probed(), 0);
    assert!(disk.open().videos().iter().any(|v| v.path == odd && says(v) == "Odd"));
}

#[test]
fn a_file_still_being_copied_waits() {
    let disk = Disk::new();
    let path = disk.films.join("Sintel.2010.mkv");
    fs::write(&path, "start").unwrap();
    let mut index = disk.open();
    let done = AtomicBool::new(false);
    let report = std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut file = File::options().append(true).open(&path).unwrap();
            while !done.load(Ordering::Relaxed) {
                std::io::Write::write_all(&mut file, b"more").unwrap();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        let report = disk.scan(&mut index);
        done.store(true, Ordering::Relaxed);
        report
    });
    assert_eq!(report.unsettled, [path.as_path()]);
    assert!(index.videos().is_empty());
    assert_eq!(disk.probed(), 0);

    disk.scan(&mut index);
    assert_eq!((index.videos().len(), disk.probed()), (1, 1));
}

#[test]
fn a_scan_can_be_stopped() {
    let disk = Disk::new();
    for name in ["Sintel.2010.mkv", "Big.Buck.Bunny.2008.mkv", "Tears.of.Steel.2012.mkv"] {
        disk.video(name);
    }
    let mut index = disk.open();
    let folders = [disk.films.clone()];
    let report = index.scan(&folders, &|p| disk.probe(p), &AtomicBool::new(true)).unwrap();
    assert!(report.cancelled && index.videos().is_empty());

    let cancel = AtomicBool::new(false);
    let stop_after_one = |path: &Path| -> Option<Probe> {
        cancel.store(true, Ordering::Relaxed);
        disk.probe(path)
    };
    let report = index.scan(&folders, &stop_after_one, &cancel).unwrap();
    assert!(report.cancelled);
    assert_eq!(index.videos().len(), 1, "what was examined is kept");
    disk.probed();
    disk.scan(&mut index);
    assert_eq!((index.videos().len(), disk.probed()), (3, 2));
}

#[test]
fn one_file_from_elsewhere() {
    let disk = Disk::new();
    let folder = disk.temp.path().join("downloads/Sintel (2010)");
    let file = folder.join("sintel.mkv");
    write(&file, "video");
    write(&folder.join("sintel.en.srt"), "1");
    write(&folder.join("poster.jpg"), "p");
    let index = disk.open();
    let video = index.describe(&file, &|p| disk.probe(p)).unwrap();
    assert_eq!((says(&video), video.minutes), ("Sintel (2010)".into(), Some(90.0)));
    assert_eq!(video.subtitles, [folder.join("sintel.en.srt")]);
    assert_eq!(video.artwork.poster, Some(folder.join("poster.jpg")));
    assert!(index.videos().is_empty(), "its folder is not taken in");
    assert!(!disk.index.exists());

    assert!(matches!(index.describe(&folder, &|_| None), Err(Error::NotAFile(_))));
    assert!(matches!(index.describe(&folder.join("no.mkv"), &|_| None), Err(Error::Io { .. })));
}

/// Path, size, date and content of everything.
fn photograph(folder: &Path) -> BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)> {
    let mut all = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let content = if meta.is_file() { fs::read(&path).unwrap() } else { Vec::new() };
            if meta.is_dir() {
                folders.push(path.clone());
            }
            all.insert(path, (meta.len(), meta.modified().unwrap(), content));
        }
    }
    all
}

#[test]
fn the_folders_of_the_user_are_left_alone() {
    let disk = Disk::new();
    let file = disk.video("Sintel (2010)/Sintel (2010).mkv");
    disk.put("Sintel (2010)/movie.nfo", "<movie><title>Sintel</title></movie>");
    disk.put("Sintel (2010)/Sintel (2010).srt", "1");
    disk.put("broken.nfo", "<<<");
    let before = photograph(&disk.films);

    let watcher = pc::watch(std::slice::from_ref(&disk.films), || {}).unwrap();
    let mut index = disk.open();
    disk.scan(&mut index);
    index.describe(&file, &|_| None).unwrap();
    index.set_match(&file, Work::typed(Kind::Film, "Sintel", None)).unwrap();
    index.remove_match(&file).unwrap();
    index.record([]).unwrap();
    drop(watcher);

    assert_eq!(photograph(&disk.films), before);
    // Only the index, whole, and the matches: no temporary file left behind.
    let mut written: Vec<String> = fs::read_dir(disk.index.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(written, ["index.json", "index.json.matches"]);
}

#[test]
fn twenty_thousand_files() {
    let disk = Disk::new();
    let old = SystemTime::now() - std::time::Duration::from_secs(3600);
    for folder in 0..200 {
        let dir = disk.films.join(format!("folder {folder}"));
        fs::create_dir(&dir).unwrap();
        for n in 0..100 {
            let file = File::create(dir.join(format!("Invented.Film.{folder}.{n}.2001.mkv"))).unwrap();
            file.set_len(1).unwrap();
            file.set_modified(old).unwrap();
        }
    }
    let calls = Cell::new(0);
    let probe = |_: &Path| {
        calls.set(calls.get() + 1);
        None
    };
    let folders = [disk.films.clone()];
    let mut index = disk.open();
    let start = Instant::now();
    index.scan(&folders, &probe, &AtomicBool::new(false)).unwrap();
    println!("first scan: {:?}", start.elapsed());
    let start = Instant::now();
    let mut index: Index = disk.open();
    println!("open: {:?}", start.elapsed());
    let start = Instant::now();
    index.scan(&folders, &probe, &AtomicBool::new(false)).unwrap();
    println!("second scan: {:?}", start.elapsed());
    let start = Instant::now();
    assert_eq!(index.videos().len(), 20_000);
    assert_eq!(index.lookups("en-US").len(), 20_000);
    println!("videos and lookups: {:?}", start.elapsed());
    assert_eq!(calls.get(), 20_000);
}
