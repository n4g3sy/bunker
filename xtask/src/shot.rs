use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::pointer::Pointer;

pub const HELP: &str = "\
options:
  --bin PATH        program to run (default: the app, debug build)
  --out DIR         where captures go (default: target/shots, which git ignores)
  --size WxH        window size in logical pixels (default 1440x900)
  --scale S         output scale (default 1)
  --rate HZ         images per second of the output (default 60)
  --env K=V         environment of the program, repeatable
  --log             print the program's output at the end
script, commands separated by ';':
  wait MS                    pause
  key NAME                   press a key: Right, Escape, space, ctrl+k
  type TEXT                  type text
  move X Y                   pointer, logical pixels
  glide X Y MS               pointer, in a straight line
  down | up | click          left button
  right-click                right button
  scroll DX DY N MS          N steps of touchpad scrolling
  shot NAME                  capture NAME.png
  burst NAME N MS            N captures, one every MS, as NAME.png, side by side
  stat                       memory and CPU time of the program
  kill                       kill -9 the program";

struct Session {
    dir: PathBuf,
    display: String,
    sway: Child,
    app: Child,
}

impl Drop for Session {
    fn drop(&mut self) {
        for child in [&mut self.app, &mut self.sway] {
            // SIGTERM would let them save state, but these are throwaway sessions.
            _ = child.kill();
            _ = child.wait();
        }
        _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let target = std::env::var("CARGO_TARGET_DIR").map_or_else(|_| PathBuf::from("target"), PathBuf::from);
    let mut bin = target.join("debug/rushes");
    let mut out = target.join("shots");
    let (mut size, mut scale, mut log) = ((1440u32, 900u32), 1f32, false);
    let mut rate = 60u32;
    let mut env = Vec::new();
    let mut script = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--bin" => bin = value()?.into(),
            "--out" => out = value()?.into(),
            "--scale" => scale = value()?.parse()?,
            "--rate" => rate = value()?.parse()?,
            "--log" => log = true,
            "--env" => {
                let pair = value()?;
                let (k, v) = pair.split_once('=').context("--env K=V")?;
                env.push((k.to_owned(), v.to_owned()));
            }
            "--size" => {
                let text = value()?;
                let (w, h) = text.split_once('x').context("--size WxH")?;
                size = (w.parse()?, h.parse()?);
            }
            "--" => break,
            _ if script.is_none() => script = Some(arg.clone()),
            _ => bail!("unexpected argument {arg}"),
        }
    }
    let program: Vec<String> = rest.cloned().collect();
    let script = script.context("no script")?;
    ensure!(bin.exists(), "{} is not built", bin.display());
    std::fs::create_dir_all(&out)?;

    let mut session = start(&bin, &program, (size, scale, rate), &env)?;
    let result = play(&mut session, &script, size, &out);
    let text = std::fs::read_to_string(session.dir.join("app.log")).unwrap_or_default();
    if log || result.is_err() {
        eprintln!("{text}");
    }
    result
}

fn start(
    bin: &Path,
    args: &[String],
    (size, scale, rate): ((u32, u32), f32, u32),
    env: &[(String, String)],
) -> Result<Session> {
    let dir = std::env::temp_dir().join(format!("rushes-shot-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let (w, h) = ((size.0 as f32 * scale).round(), (size.1 as f32 * scale).round());
    std::fs::write(
        dir.join("sway.conf"),
        format!(
            "output HEADLESS-1 mode --custom {w}x{h}@{rate}Hz scale {scale}\nxwayland disable\ndefault_border none\n\
             seat seat0 fallback true\nfocus_follows_mouse no\nfor_window [app_id=\".*\"] fullscreen enable\n"
        ),
    )?;
    let mut sway = Command::new("sway")
        .arg("-c")
        .arg(dir.join("sway.conf"))
        .env("XDG_RUNTIME_DIR", &dir)
        .env("WLR_BACKENDS", "headless")
        .env("WLR_LIBINPUT_NO_DEVICES", "1")
        .env("WLR_RENDERER", "gles2")
        .env("WLR_RENDER_DRM_DEVICE", "/dev/dri/renderD128")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(dir.join("sway.log"))?)
        .spawn()
        .context("sway is not installed: scripts/setup.sh")?;
    let display = match wait_for_socket(&dir) {
        Some(name) => name,
        None => {
            _ = sway.kill();
            bail!("sway did not start:\n{}", std::fs::read_to_string(dir.join("sway.log"))?);
        }
    };
    let log = std::fs::File::create(dir.join("app.log"))?;
    let app = Command::new(bin)
        .args(args)
        .env("XDG_RUNTIME_DIR", &dir)
        .env("WAYLAND_DISPLAY", &display)
        .env_remove("DISPLAY")
        .env("RUST_BACKTRACE", "1")
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn();
    match app {
        Ok(app) => Ok(Session { dir, display, sway, app }),
        Err(error) => {
            _ = sway.kill();
            Err(error).with_context(|| format!("starting {}", bin.display()))
        }
    }
}

fn wait_for_socket(dir: &Path) -> Option<String> {
    for _ in 0..50 {
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("wayland-") && !name.ends_with(".lock") {
                return Some(name);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

fn play(session: &mut Session, script: &str, size: (u32, u32), out: &Path) -> Result<()> {
    let mut pointer = Pointer::connect(&session.dir.join(&session.display), size)?;
    let mut at = (size.0 as f32 / 2., size.1 as f32 / 2.);
    for command in script.split(';').map(str::trim).filter(|c| !c.is_empty()) {
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        let words: Vec<&str> = rest.split_whitespace().collect();
        let number = |i: usize| -> Result<f32> {
            words.get(i).with_context(|| format!("`{command}`: missing argument"))?.parse().context(command.to_owned())
        };
        if name != "kill"
            && let Some(status) = session.app.try_wait()?
        {
            bail!("the program ended before `{command}`: {status}");
        }
        match name {
            "wait" => sleep(number(0)?),
            "key" => press(session, words.first().context("key NAME")?)?,
            "type" => tool(session, "wtype", &["-s", "60", "-d", "30", rest])?,
            "move" => {
                at = (number(0)?, number(1)?);
                pointer.move_to(at.0, at.1)?;
            }
            "glide" => {
                let (to, ms) = ((number(0)?, number(1)?), number(2)?);
                let start = Instant::now();
                loop {
                    let t = (start.elapsed().as_secs_f32() * 1000. / ms.max(1.)).min(1.);
                    pointer.move_to(at.0 + (to.0 - at.0) * t, at.1 + (to.1 - at.1) * t)?;
                    if t >= 1. {
                        break;
                    }
                    sleep(8.);
                }
                at = to;
            }
            "down" => pointer.button(true)?,
            "up" => pointer.button(false)?,
            "click" => {
                pointer.button(true)?;
                sleep(40.);
                pointer.button(false)?;
            }
            "right-click" => {
                pointer.right_button(true)?;
                sleep(40.);
                pointer.right_button(false)?;
            }
            "scroll" => {
                for _ in 0..number(2)? as usize {
                    pointer.scroll(number(0)?.into(), number(1)?.into())?;
                    sleep(number(3)?);
                }
            }
            "shot" => {
                let file = out.join(format!("{rest}.png"));
                tool(session, "grim", &["-t", "png", "-l", "1", &file.to_string_lossy()])?;
                println!("{}", file.display());
            }
            "burst" => burst(session, words.first().context("burst NAME N MS")?, number(1)? as usize, number(2)?, out)?,
            "stat" => stat(session)?,
            "kill" => session.app.kill()?,
            _ => bail!("unknown command `{command}`"),
        }
    }
    Ok(())
}

fn sleep(ms: f32) {
    std::thread::sleep(Duration::from_secs_f32(ms.max(0.) / 1000.));
}

fn tool(session: &Session, name: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(name)
        .args(args)
        .env("XDG_RUNTIME_DIR", &session.dir)
        .env("WAYLAND_DISPLAY", &session.display)
        .status()
        .with_context(|| format!("{name} is not installed: scripts/setup.sh"))?;
    ensure!(status.success(), "{name} failed");
    Ok(())
}

fn press(session: &Session, chord: &str) -> Result<()> {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let key = parts.pop().context("no key")?;
    // wtype installs a new keymap on each run; a key sent right away can arrive before the program has it.
    let mut args = vec!["-s", "60"];
    parts.iter().for_each(|m| args.extend(["-M", m]));
    args.extend(["-k", key]);
    parts.iter().for_each(|m| args.extend(["-m", m]));
    tool(session, "wtype", &args)
}

fn burst(session: &Session, name: &str, count: usize, every: f32, out: &Path) -> Result<()> {
    let start = Instant::now();
    let mut files = Vec::new();
    for i in 0..count {
        sleep(i as f32 * every - start.elapsed().as_secs_f32() * 1000.);
        let file = session.dir.join(format!("burst-{i:03}.ppm")).to_string_lossy().into_owned();
        let at = start.elapsed().as_millis();
        tool(session, "grim", &["-t", "ppm", &file])?;
        files.push((file, at));
    }
    let to = out.join(format!("{name}.png"));
    let mut montage = Command::new("montage");
    for (file, at) in &files {
        montage.args(["-label", &format!("{at} ms"), file]);
    }
    let status = montage.args(["-resize", "50%", "-tile", "3x", "-geometry", "+4+4"]).arg(&to).status()?;
    ensure!(status.success(), "montage failed");
    println!("{}", to.display());
    Ok(())
}

fn stat(session: &Session) -> Result<()> {
    let proc = PathBuf::from(format!("/proc/{}", session.app.id()));
    let status = std::fs::read_to_string(proc.join("status"))?;
    let field = |name: &str| status.lines().find(|l| l.starts_with(name)).map_or("", |l| l[name.len()..].trim());
    let cpu = std::fs::read_to_string(proc.join("stat"))?;
    // Fields 14 and 15, counted after the program name, which may hold spaces. In hundredths of a second.
    let ticks: Vec<f32> =
        cpu.rsplit(')').next().unwrap_or("").split_whitespace().skip(11).take(2).flat_map(str::parse).collect();
    let fds = std::fs::read_dir(proc.join("fd"))?.count();
    println!(
        "rss {}  anon {}  cpu {:.2} s  fds {fds}",
        field("VmRSS:"),
        field("RssAnon:"),
        ticks.iter().sum::<f32>() / 100.
    );
    Ok(())
}
