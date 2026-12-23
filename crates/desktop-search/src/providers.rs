//! The QML image providers. A file is named by its `pg_model::image::ImageKey` text, which that type's `Display` writes and
//! `parse` reads (the layout is documented there; `GalleryModel::image_key` builds it): the version changes whenever the
//! image does, so Qt's pixmap cache never serves a
//! stale one, and `turns` are the quarter turns the user asked for that aren't in the file yet: the image is served
//! already turned by them, so every view shows a turn at once. Each image comes from one view of the file (`pg_app::App`'s
//! image methods): a thumbnail the cache keeps for the file as the key names it, from the key alone; anything else from
//! the catalog alone, turned by its own turns. A request racing a written turn then shows the file turned once, either
//! way, and the model's refresh changes the key.
//! The URLs are `pg_client::image`'s, which builds and reads them; a provider is registered for each of its
//! `Provider`s (the App's lib.rs), and its requests come here as that provider's `ImageKind`.
//!
//! A thin C++ `QQuickAsyncImageProvider` (cpp/providers.cpp) queues each request on a thread pool and calls
//! `load_image` here. A thumbnail is decoded here, by Qt (`QImage::fromData`, as an `Image` would), from the
//! bytes where they are: a cached one in the thread's buffer (`JPEG`), kept for the next one; one made on a miss in
//! its own, which then moves to the cache's writer. Neither is copied.

use crate::bridges::providers_bridge::ffi;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cxx::UniquePtr;
use pg_app::yandex::images::{Fetched, Waiter};

use cxx_qt_lib::QImage;
use ffi::{ImageKind, PixelFormat, Pixels};

use pg_client::image::{ImageRequest, Provider};
use pg_model::image::{ImageKey, View};
use pg_model::size::ThumbHeight;
use pg_model::turns::Turns;
use pg_render::display::Rgba;

use pg_desktop_core::app;
use pg_desktop_core::rows::qt_int_exact;

thread_local! {
    /// The provider thread's buffer for cached thumbnails' bytes, kept from one to the next.
    static JPEG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Why a picture the providers serve didn't load.
#[derive(Debug, thiserror::Error)]
enum Error {
    /// The image layer refused the request: the original, the cached thumbnail or its turn (`pg_app::Error`).
    #[error(transparent)]
    App(#[from] pg_app::Error),
    /// The bytes aren't an image Qt reads.
    #[error("not an image Qt reads")]
    NotAnImage,
    /// The image is wider than Qt's int sizes hold.
    #[error("image too wide for Qt")]
    TooWide,
    /// The image is higher than Qt's int sizes hold.
    #[error("image too high for Qt")]
    TooHigh,
    /// A Yandex picture is answered by `load_yandex`, not by the image path.
    #[error("a Yandex picture is answered by load_yandex")]
    YandexRequest,
}

fn failed() -> Pixels {
    Pixels { width: 0, height: 0, format: PixelFormat::Image, data: Vec::new(), image: QImage::default() }
}

/// A thumbnail `height` px high of the key's file (`App::thumbnail`), decoded, or turned by its turns. One made on a
/// miss moves to the cache's writer once decoded. A cached one that doesn't decode is dropped from the cache, so that
/// the next pass at its height makes it anew from the original.
fn thumbnail(key: ImageKey, height: ThumbHeight) -> Result<Pixels, Error> {
    let app = app::get();
    let file = key.file;
    JPEG.with_borrow_mut(|jpeg| -> Result<Pixels, Error> {
        let thumb = app.images().thumbnail(key, height, jpeg)?;
        let bytes = thumb.made.as_ref().map_or(&jpeg[..], |(made, _)| made);
        let pixels = if thumb.turns == Turns::NONE {
            QImage::from_data(bytes, None).ok_or(Error::NotAnImage).map(|image| Pixels {
                width: 0,
                height: 0,
                format: PixelFormat::Image,
                data: Vec::new(),
                image,
            })
        } else {
            app.images().turn_jpeg(bytes, thumb.turns).map_err(Error::App).and_then(upload)
        };
        if let Some((made, keep)) = thumb.made {
            app.images().keep(keep, made);
        } else if let Some(at) = thumb.kept_at
            && pixels.is_err()
            && let Err(e) = app.images().forget_thumb(file, at)
        {
            tracing::warn!("thumbnail {} at {at} px: dropping it failed: {}", file.get(), pg_model::error::chain(&e));
        }
        pixels
    })
}

/// `img` as a texture Qt's scene graph uploads as it is (`QSGPlainTexture`): RGBX8888 for an opaque image, RGBA8888
/// premultiplied otherwise (any other format it converts on the render thread, a copy at every upload). The
/// premultiplication rounds as Qt's own (`qPremultiply`). An error when a side is past what Qt's int sizes hold.
fn upload(img: Rgba) -> Result<Pixels, Error> {
    Ok(Pixels {
        width: qt_int_exact(img.width).ok_or(Error::TooWide)?,
        height: qt_int_exact(img.height).ok_or(Error::TooHigh)?,
        format: if img.opaque { PixelFormat::Rgbx8888 } else { PixelFormat::Rgba8888Premultiplied },
        data: img.pixels,
        image: QImage::default(),
    })
}

/// The bridge's kind of the provider `provider`: the one map between the two.
pub fn kind_of(provider: Provider) -> ImageKind {
    match provider {
        Provider::Thumb => ImageKind::Thumb,
        Provider::Thumbhash => ImageKind::Thumbhash,
        Provider::Full => ImageKind::Full,
        Provider::Yandex => ImageKind::Yandex,
    }
}

/// A Yandex result's picture, decoded from the file the search holds: the grid picture (the JPEG the search made of its
/// file), or the file as its host gave it, decoded as its first frame (the preview's still, under the preview's turn; an
/// animation is played from the same file by `ResultAnimationPlayer`).
fn yandex_pixels(picture: &Fetched, original: bool) -> Result<Pixels, Error> {
    let bytes = if original { &picture.file.bytes } else { &picture.grid };
    let image = QImage::from_data(bytes, None).ok_or(Error::NotAnImage)?;
    Ok(Pixels { width: 0, height: 0, format: PixelFormat::Image, data: Vec::new(), image })
}

#[expect(unsafe_code, reason = "a job of the C++ side is handed from thread to thread, as the SAFETY comment says")]
#[expect(
    clippy::non_send_fields_in_send_ty,
    reason = "the SAFETY comment below: the queue's mutex guards the job, and one holder has it at a time"
)]
// SAFETY: a job is a C++ object with no thread affinity: the queue's mutex guards it, and a waiter holds it only until
// it is woken, from any thread, which hands it back to the queue. Only one holder has it at a time.
unsafe impl Send for ffi::YandexJob {}

/// The job of a waiting Yandex request: held by the waiter until its result settles, then given back to its queue. The
/// cell holds the job while the waiter is registered; whichever takes it first (the wake, or the cancel check) owns it.
pub struct JobWaiter {
    job: Arc<Mutex<Option<UniquePtr<ffi::YandexJob>>>>,
}

impl Waiter for JobWaiter {
    fn wake(self: Box<Self>) {
        let job = self.job.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(job) = job {
            ffi::resume_yandex(job);
        }
    }

    /// A waiter whose job was already given back is spent: it counts as cancelled, so it is pruned.
    fn cancelled(&self) -> bool {
        match self.job.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            Some(job) => ffi::yandex_job_cancelled(job),
            None => true,
        }
    }
}

/// A Yandex request's job, run on a provider thread (`cpp/yandex_jobs.h`). The picture is delivered now when it is in;
/// otherwise the job goes to a waiter, which resumes it when the result settles (or the images stop, or the scheduler
/// fails). The job is delivered to exactly once, by whichever holder answers it.
pub fn load_yandex(id: &str, job: UniquePtr<ffi::YandexJob>) {
    let Some(ImageRequest::Yandex { id, original }) = ImageRequest::parse(Provider::Yandex, id) else {
        tracing::warn!("image yandex {id}: not a request");
        ffi::deliver_yandex(&job, failed());
        return;
    };
    let cell = Arc::new(Mutex::new(Some(job)));
    let waiter = Box::new(JobWaiter { job: Arc::clone(&cell) });
    let Some(answer) = app::get().yandex().image_or_wake(id, waiter) else {
        // Registered: the waiter now holds the job, and resumes it once the result settles.
        return;
    };
    // Answered at once, so no waiter holds the job: this is its delivery.
    let Some(job) = cell.lock().unwrap_or_else(PoisonError::into_inner).take() else {
        return;
    };
    let pixels = match answer {
        Ok(picture) => yandex_pixels(&picture, original).unwrap_or_else(|e| {
            tracing::warn!("image yandex {id}: {}", pg_model::error::chain(&e));
            failed()
        }),
        Err(e) => {
            tracing::warn!("image yandex {id}: {e}");
            failed()
        }
    };
    ffi::deliver_yandex(&job, pixels);
}

/// The fit error code of a fit that failed (`GalleryModel.viewedFitError`): 1 the original is unavailable, 2 it doesn't
/// decode, 3 it was being rewritten past the wait. Any other failure is shown as the original being unavailable.
fn fit_code(error: &Error) -> i32 {
    match error {
        Error::App(pg_app::Error::Undecodable(_)) => 2,
        Error::App(pg_app::Error::Rewriting(_)) => 3,
        _ => 1,
    }
}

/// The pool threads labelled so far (`qt-thumb-1`, `qt-full-2`, ...), across the providers: each label's number.
static POOL_THREADS: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Whether this pool thread has its label already.
    static LABELLED: Cell<bool> = const { Cell::new(false) };
}

/// Names the calling thread, one of a provider's Qt pool threads (cpp/providers.cpp: Qt names them none, so the log showed
/// them as `tid N`), for the log and the watchdog (`pg_span::set_thread_label`), on its first request: `qt-<kind>-<n>`,
/// the kind of the provider that first used it.
fn label_pool_thread(kind: ImageKind) {
    if LABELLED.with(|labelled| labelled.replace(true)) {
        return;
    }
    let number = POOL_THREADS.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    let kind = format!("{kind:?}").to_lowercase();
    pg_span::set_thread_label(&format!("qt-{kind}-{number}"));
}

/// The image a request for `kind` and `id` (the URL's part after the provider's name, `pg_client::image`) asks for.
pub fn load_image(kind: ImageKind, id: &str) -> Pixels {
    label_pool_thread(kind);
    let provider = Provider::ALL.into_iter().find(|&p| kind_of(p) == kind);
    let Some(request) = provider.and_then(|provider| ImageRequest::parse(provider, id)) else {
        tracing::warn!("image {kind:?} {id}: not a request");
        return failed();
    };
    // A fit of the viewer's picture reports its outcome to the model, which shows the failure's cause in the HUD.
    let fit = match &request {
        ImageRequest::Full { key, view: View::Fit(..) } => Some(key.file),
        _ => None,
    };
    let result = match request {
        ImageRequest::Thumb { key, height } => thumbnail(key, height),
        ImageRequest::Thumbhash { key } => {
            app::get().images().placeholder(key.file).map_err(Error::App).and_then(upload)
        }
        ImageRequest::Full { key, view } => {
            app::get().images().full_image(key.file, view).map_err(Error::App).and_then(upload)
        }
        ImageRequest::Yandex { .. } => Err(Error::YandexRequest),
    };
    if let Some(file) = fit {
        let code = result.as_ref().map_or_else(fit_code, |_| 0);
        pg_desktop_core::fit::report(pg_desktop_core::fit::FitOutcome { file, code });
    }
    result.unwrap_or_else(|e| {
        // An undecodable original is logged where the image layer finds it (once per file, while it is recent), so it is
        // not logged again for each request. Every other failure is logged here, the unavailable original and a region
        // that failed included.
        let logged_there = matches!(e, Error::App(pg_app::Error::Undecodable(_)));
        if !logged_there {
            tracing::warn!("image {kind:?} {id}: {}", pg_model::error::chain(&e));
        }
        failed()
    })
}
