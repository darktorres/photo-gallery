//! The cxx-qt bridge of [`crate::providers`]: the declarations alone, so that the allow the macro's output needs is
//! on the `bridges` module (`lib.rs`), not on anything written here.

use crate::providers::{load_image, load_yandex};

#[cxx_qt::bridge]
pub mod ffi {
    /// Which provider a request is for: the `image://` name it is registered under (lib.rs).
    #[namespace = "pg"]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u8)]
    pub enum ImageKind {
        Thumb,
        Thumbhash,
        Full,
        /// A Yandex result's picture: its grid picture (`image://yandex/<result id>`), or its file as the host gave it
        /// (`image://yandex/<result id>/original`).
        Yandex,
    }

    /// How a `Pixels` holds its image: `Image` is a `QImage` (a decoded thumbnail, in `image`); the others are raw
    /// pixels in `data` (`pg_render::display::Rgba`), which Qt takes as they are, without a copy.
    #[namespace = "pg"]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u8)]
    pub enum PixelFormat {
        Image,
        Rgbx8888,
        Rgba8888Premultiplied,
    }

    /// An image for the C++ side, in `format`. A null `image` or an empty `data` means it failed.
    #[namespace = "pg"]
    struct Pixels {
        width: i32,
        height: i32,
        format: PixelFormat,
        data: Vec<u8>,
        image: QImage,
    }

    extern "Rust" {
        #[namespace = "pg"]
        fn load_image(kind: ImageKind, id: &str) -> Pixels;

        /// A Yandex picture's job, run on a provider thread: answered now, or kept by a waiter until its result settles (see
        /// `providers::load_yandex`). The job is owned by one holder at a time.
        #[namespace = "pg"]
        fn load_yandex(id: &str, job: UniquePtr<YandexJob>);
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qimage.h");
        type QImage = cxx_qt_lib::QImage;

        include!("cxx-qt-lib/qqmlimageproviderbase.h");
        type QQmlImageProviderBase = cxx_qt_lib::QQmlImageProviderBase;

        include!("pg-desktop/cpp/yandex_jobs.h");
        /// A Yandex request's job (`pg::YandexJob`): the id, the response's link, and the queue it returns to.
        #[namespace = "pg"]
        type YandexJob;

        include!("pg-desktop/cpp/providers.h");
        /// A new provider of `kind`; the engine takes ownership.
        #[namespace = "pg"]
        fn new_image_provider(kind: ImageKind) -> *mut QQmlImageProviderBase;

        /// Gives a job back to its queue, to run again (its result has settled, or its waiter was woken).
        #[namespace = "pg"]
        fn resume_yandex(job: UniquePtr<YandexJob>);
        /// Whether the job's request was cancelled (its response is gone or Qt cancelled it).
        #[namespace = "pg"]
        fn yandex_job_cancelled(job: &YandexJob) -> bool;
        /// Delivers the picture to the job's response, on the GUI thread.
        #[namespace = "pg"]
        fn deliver_yandex(job: &YandexJob, pixels: Pixels);
    }
}

// SAFETY: a job is a C++ object with no thread affinity: the queue's mutex guards it, and a waiter holds it only until it
// is woken, from any thread, which hands it back to the queue. Only one holder has it at a time.
unsafe impl Send for ffi::YandexJob {}
