//! Images on screen: asked for by name and size, decoded in the background, freed when the budget is reached.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use artwork::{Pixels, Shelf};
use gpui::{
    App, AsyncApp, Bounds, Corners, Global, ImageId, IntoElement, Pixels as Px, RenderImage, Rgba, Styled, Task,
    Window, canvas, fill, point, px, size,
};
use library::Art;

use crate::anim;
use crate::theme::Theme;

/// Reads the bytes of an image, on a background thread.
pub type Fetch = Arc<dyn Fn(&Art) -> Result<Vec<u8>, artwork::Error> + Send + Sync>;

/// Memory for decoded images on a screen of plain density. The graphics card has as much again. A full wall at 1440 × 900 needs about 12 MB, a picture 4 MB.
const BUDGET: usize = 96 << 20;
/// Same, at most: a density of two needs four times as much for the same images.
const MOST: usize = 240 << 20;
/// An image that had to be waited for comes in over its empty tile.
const APPEAR: Duration = Duration::from_millis(220);
/// Images decoded at the same time.
const WORKERS: usize = 3;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    art: Art,
    width: u32,
    height: u32,
}

struct Gallery {
    shelf: Shelf<Key, Arc<RenderImage>>,
    fetch: Fetch,
    /// Asked for in this frame and not ready. The last one asked is decoded first.
    wanted: Vec<Key>,
    /// Likely to be asked for soon. They wait for all the others.
    ahead: Vec<Key>,
    /// Those of `loading` that nothing on screen waits for.
    early: HashSet<Key>,
    loading: HashMap<Key, Task<()>>,
    failed: HashSet<Key>,
    /// The images that are coming in, and when each was first painted.
    fresh: HashMap<ImageId, Option<Instant>>,
    scale: f32,
}

struct Shared(Rc<RefCell<Gallery>>);
impl Global for Shared {}

/// Must be called once, before any image is drawn.
pub fn init(fetch: Fetch, cx: &mut App) {
    cx.set_global(Shared(Rc::new(RefCell::new(Gallery {
        shelf: Shelf::new(BUDGET),
        fetch,
        wanted: Vec::new(),
        ahead: Vec::new(),
        early: HashSet::new(),
        loading: HashMap::new(),
        failed: HashSet::new(),
        fresh: HashMap::new(),
        scale: 0.,
    }))));
}

/// The image, once decoded, to cover `width` × `height` logical pixels. Asking for it starts the work.
pub fn get(art: &Art, width: f32, height: f32, window: &Window, cx: &App) -> Option<Arc<RenderImage>> {
    let key = key(art, width, height, window);
    let mut gallery = cx.try_global::<Shared>()?.0.borrow_mut();
    if let Some(image) = gallery.shelf.get(&key) {
        return Some(image.clone());
    }
    gallery.early.remove(&key);
    if !gallery.failed.contains(&key) && !gallery.loading.contains_key(&key) {
        gallery.wanted.push(key);
    }
    None
}

/// Reads an image before it is asked for, once nothing on screen waits for another.
pub fn ahead(art: &Art, width: f32, height: f32, window: &Window, cx: &App) {
    let Some(shared) = cx.try_global::<Shared>() else { return };
    let key = key(art, width, height, window);
    let gallery = &mut *shared.0.borrow_mut();
    let known = gallery.shelf.get(&key).is_some() || gallery.failed.contains(&key);
    if !known && !gallery.loading.contains_key(&key) {
        gallery.ahead.push(key);
    }
}

/// Whether an image that is not there yet can still come.
pub fn comes(art: &Art, width: f32, height: f32, window: &Window, cx: &App) -> bool {
    let key = key(art, width, height, window);
    cx.try_global::<Shared>().is_some_and(|shared| !shared.0.borrow().failed.contains(&key))
}

fn key(art: &Art, width: f32, height: f32, window: &Window) -> Key {
    let scale = window.scale_factor();
    // Steps of 16 pixels: a poster that grows by a hair must not be decoded again.
    let step = |v: f32| ((v * scale / 16.).ceil() as u32).max(1) * 16;
    Key { art: art.clone(), width: step(width), height: step(height) }
}

/// Forgets failures: the server is back.
pub fn retry(cx: &App) {
    if let Some(shared) = cx.try_global::<Shared>() {
        shared.0.borrow_mut().failed.clear();
    }
}

/// Memory used by decoded images, in bytes.
pub fn used(cx: &App) -> usize {
    cx.try_global::<Shared>().map_or(0, |shared| shared.0.borrow().shelf.used())
}

/// To be called once per frame, after the screen has asked for its images: frees what no longer fits and starts
/// decoding. What is no longer on screen is no longer waited for, so a fast scroll does not queue thousands of posters.
pub fn end_frame(window: &mut Window, cx: &mut App) {
    let Some(shared) = cx.try_global::<Shared>().map(|s| s.0.clone()) else { return };
    let scale = window.scale_factor();
    let freed = {
        let mut gallery = shared.borrow_mut();
        if gallery.scale != scale {
            gallery.scale = scale;
            gallery.shelf.set_budget(((BUDGET as f32 * scale * scale) as usize).clamp(BUDGET, MOST));
            // The budget is here. An image that GPUI would throw away on its own comes back in the middle of a frame.
            window.set_inactive_image_bytes(usize::MAX);
        }
        gallery.shelf.end_frame()
    };
    if !freed.is_empty() {
        for image in &freed {
            shared.borrow_mut().fresh.remove(&image.id);
            // GPUI keeps the texture of every image it ever painted until told otherwise.
            cx.drop_image(image.clone(), Some(window));
        }
        // Giving megabytes back to the system takes time too.
        cx.background_executor().spawn(async move { drop(freed) }).detach();
    }
    start(&shared, window, cx);
}

fn start(shared: &Rc<RefCell<Gallery>>, window: &Window, cx: &mut App) {
    let mut gallery = shared.borrow_mut();
    let handle = window.window_handle();
    while gallery.loading.len() < WORKERS {
        let key = match gallery.wanted.pop() {
            Some(key) => key,
            // One at a time, and the first asked first: a worker stays free for what the screen needs.
            None if gallery.loading.is_empty() && !gallery.ahead.is_empty() => {
                let key = gallery.ahead.remove(0);
                gallery.early.insert(key.clone());
                key
            }
            None => break,
        };
        if gallery.loading.contains_key(&key) {
            continue;
        }
        let (fetch, wanted, uploader) = (gallery.fetch.clone(), key.clone(), window.image_uploader());
        let decoded = cx.background_executor().spawn(async move {
            let part = if let Art::Part(_, part) = wanted.art { Some(part) } else { None };
            let pixels = artwork::decode_part(&fetch(&wanted.art)?, part, wanted.width, wanted.height)?;
            let ready = texture(pixels);
            if let Some((image, _)) = &ready
                && let Err(error) = uploader.upload(image)
            {
                // It is sent when it is painted, then.
                log::warn!("an image was not sent ahead: {error}");
            }
            Ok::<_, artwork::Error>(ready)
        });
        let (shared, name) = (shared.clone(), key.clone());
        let task = cx.spawn(async move |cx: &mut AsyncApp| {
            let decoded = decoded.await;
            let mut gallery = shared.borrow_mut();
            // The task ends here: dropping it from the map does not cancel anything that matters.
            if let Some(task) = gallery.loading.remove(&name) {
                task.detach();
            }
            let early = gallery.early.remove(&name);
            match decoded {
                Ok(Some((image, bytes))) => {
                    if !early {
                        gallery.fresh.insert(image.id, None);
                    }
                    _ = gallery.shelf.insert(name, image, bytes);
                }
                Ok(None) => _ = gallery.failed.insert(name),
                Err(error) => {
                    log::debug!("an image cannot be shown: {error}");
                    gallery.failed.insert(name);
                }
            }
            drop(gallery);
            // The next frame asks again for what it still needs, and that starts the next ones.
            _ = handle.update(cx, |_, window, _| window.refresh());
        });
        gallery.loading.insert(key, task);
    }
    gallery.wanted.clear();
    gallery.ahead.clear();
}

fn texture(pixels: Pixels) -> Option<(Arc<RenderImage>, usize)> {
    let bytes = pixels.bgra.len();
    let buffer = image::RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra)?;
    Some((Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])), bytes))
}

/// Paints `image` so that it covers the element, cropped around the centre, or the tile colour while it is missing.
pub fn cover(image: Option<Arc<RenderImage>>, radius: f32, theme: &Theme) -> impl IntoElement + Styled + use<> {
    cover_at(image, radius, 0.5, theme)
}

/// An image that may be transparent, a logo: nothing is painted behind it while it comes in.
pub fn bare(image: Arc<RenderImage>, radius: f32) -> impl IntoElement + Styled + use<> {
    let clear = gpui::rgba(0);
    canvas(|_, _, _| (), move |bounds, (), window, cx| paint_cover(bounds, radius, 0.5, &image, clear, window, cx))
        .size_full()
}

/// An image that follows a hand, a moment of the film under the pointer: it is there at once.
pub fn instant(image: Arc<RenderImage>, radius: f32) -> impl IntoElement + Styled + use<> {
    canvas(|_, _, _| (), move |bounds, (), window, _| paint_whole(bounds, radius, 0.5, &image, 1., window)).size_full()
}

/// Same as [`cover`], choosing what stays when the image is too tall: 0 keeps the top.
pub fn cover_at(
    image: Option<Arc<RenderImage>>,
    radius: f32,
    keep: f32,
    theme: &Theme,
) -> impl IntoElement + Styled + use<> {
    let tile = theme.tile;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| match &image {
            Some(image) => paint_cover(bounds, radius, keep, image, tile, window, cx),
            None => window.paint_quad(fill(bounds, tile).corner_radii(px(radius))),
        },
    )
    .size_full()
}

/// How much of an image shows: it comes in when it had to be waited for.
pub fn presence(image: &RenderImage, window: &Window, cx: &App) -> f32 {
    let Some(shared) = cx.try_global::<Shared>() else { return 1. };
    let mut gallery = shared.0.borrow_mut();
    let Some(since) = gallery.fresh.get_mut(&image.id) else { return 1. };
    let now = anim::now(cx);
    let t = now.saturating_duration_since(*since.get_or_insert(now)).as_secs_f32() / APPEAR.as_secs_f32();
    if t >= 1. || cx.reduce_motion() {
        gallery.fresh.remove(&image.id);
        return 1.;
    }
    window.request_animation_frame();
    t * (2. - t)
}

/// `blank` is the colour of the tile while the image comes in.
pub fn paint_cover(
    bounds: Bounds<Px>,
    radius: f32,
    keep: f32,
    image: &Arc<RenderImage>,
    blank: Rgba,
    window: &mut Window,
    cx: &App,
) {
    let shown = presence(image, window, cx);
    if shown < 1. {
        window.paint_quad(fill(bounds, blank).corner_radii(px(radius.max(0.))));
    }
    paint_whole(bounds, radius, keep, image, shown, window);
}

fn paint_whole(
    bounds: Bounds<Px>,
    radius: f32,
    keep: f32,
    image: &Arc<RenderImage>,
    opacity: f32,
    window: &mut Window,
) {
    let natural = image.size(0);
    let (w, h) = (natural.width.0 as f32, natural.height.0.max(1) as f32);
    let ratio = (f32::from(bounds.size.width) / w).max(f32::from(bounds.size.height) / h);
    let whole = size(px(w * ratio), px(h * ratio));
    let at = point(
        bounds.origin.x - (whole.width - bounds.size.width) / 2.,
        bounds.origin.y - (whole.height - bounds.size.height) * keep,
    );
    let radii = Corners::all(px(radius.max(0.)));
    let painted = window.with_opacity(opacity, |window| {
        window.paint_image(bounds, Bounds::new(at, whole), radii, image.clone(), 0, false)
    });
    if let Err(error) = painted {
        log::warn!("an image cannot be painted: {error}");
    }
}
