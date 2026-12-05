// QQuickAsyncImageProvider front end for the Rust image loaders (src/providers.rs).
#pragma once

#include <QtQml/QQmlImageProviderBase>

#include <cstdint>
#include <memory>

// The same path the bridge includes (providers_bridge.rs), so that cxx-qt's copy of the header and this one are one file: two
// copies would define the job and queue types twice.
#include "pg-desktop-search/cpp/yandex_jobs.h"

namespace pg {

// providers.rs's ImageKind, declared as cxx generates it (repr u8). This header is included before cxx's own
// declarations, so the types are only forward-declared here.
enum class ImageKind : std::uint8_t;
struct Pixels;

// A new provider of the given kind; the QML engine takes ownership.
QQmlImageProviderBase* new_image_provider(ImageKind kind);

// The Yandex job functions the Rust bridge calls (defined in providers.cpp).
void resume_yandex(std::unique_ptr<YandexJob> job);
bool yandex_job_cancelled(const YandexJob& job);
void deliver_yandex(const YandexJob& job, Pixels pixels);

}  // namespace pg
