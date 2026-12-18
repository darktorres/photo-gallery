// The window's key filter (held_keys.h). It sees each window's ShortcutOverride, KeyPress and KeyRelease before the window does.
//
// Qt marks a press as a repeat from the platform's flag, and the flag is not enough: Qt also marks a key as newly pressed
// when a modifier changes while it is held (qwindowskeymapper.cpp), and Windows sends a held key as release and press pairs.
// So the filter keeps the set of keys that are down, and decides for each press from that set:
//
//  - A press of a key that is down was never let go, so it is a repeat, and the window gets it as one (sent on with its
//    repeat flag set). The override of the press comes first, so the decision is made there, and a repeat is accepted so that
//    no window shortcut fires on it.
//  - A key that was down when a layer opened or closed is spent: its repeats are dropped until it is let go.
//  - A release that is itself a repeat (Windows' pairs) keeps the key down. A real release takes it off the set.
//  - Keys are known by their scan code, so Shift+Tab, pressed as Backtab and released as Tab, is one key. An event with
//    no scan code (Qt Test's) is known by its Qt key.
//  - The sets empty when a window loses the focus.

#include "held_keys.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QEvent>
#include <QtCore/QHash>
#include <QtCore/QObject>
#include <QtCore/QSet>
#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
#include <QtGui/QWindow>

namespace pg {
namespace {

// A key's identity: its scan code, or, when Qt has none, its Qt key in a range no scan code takes.
quint64 identity_of(const QKeyEvent* key) {
    if (key->nativeScanCode() != 0) {
        return quint64(key->nativeScanCode());
    }
    return (quint64(1) << 32) | quint64(quint32(key->key()));
}

class HeldKeys : public QObject {
protected:
    bool eventFilter(QObject* watched, QEvent* event) override;

public:
    using QObject::QObject;

    void layer_changed() {
        spent_ = down_;
    }

private:
    // Each press of a key is one of these, decided when the override or the press arrives.
    bool press(quint64 id) {
        const bool repeat = down_.contains(id) || spent_.contains(id);
        down_.insert(id);
        return repeat;
    }

    void forget() {
        down_.clear();
        spent_.clear();
        decided_.clear();
    }

    QSet<quint64> down_;
    QSet<quint64> spent_;
    // The decision for a press whose override came and whose key press has not yet (true: a repeat).
    QHash<quint64, bool> decided_;
    // Set while the filter sends a repeat on, so that the filter lets that event through.
    bool sending_ = false;
};

HeldKeys* installed = nullptr;

bool HeldKeys::eventFilter(QObject* watched, QEvent* event) {
    if (sending_) {
        return false;
    }
    if (event->type() == QEvent::WindowDeactivate) {
        if (qobject_cast<QWindow*>(watched) != nullptr) {
            forget();
        }
        return false;
    }
    if (event->type() != QEvent::ShortcutOverride && event->type() != QEvent::KeyPress &&
        event->type() != QEvent::KeyRelease) {
        return false;
    }
    // The window's own events. A key event also reaches the items the window passes it to, and those are not decided here.
    if (qobject_cast<QWindow*>(watched) == nullptr) {
        return false;
    }
    auto* key = static_cast<QKeyEvent*>(event);
    const quint64 id = identity_of(key);

    switch (event->type()) {
    case QEvent::ShortcutOverride: {
        const bool repeat = press(id);
        decided_.insert(id, repeat);
        if (repeat) {
            // A repeat is not a shortcut: the window's shortcuts leave it to the window.
            key->accept();
        }
        return false;
    }
    case QEvent::KeyPress: {
        bool repeat = false;
        if (const auto decision = decided_.find(id); decision != decided_.end()) {
            repeat = decision.value();
            decided_.erase(decision);
        } else {
            repeat = press(id);
        }
        if (!repeat) {
            return false;
        }
        if (spent_.contains(id)) {
            // A repeat of a key that was held when the layer changed goes nowhere.
            key->accept();
            return true;
        }
        if (key->isAutoRepeat()) {
            return false;
        }
        // The key was never let go, so it is a repeat, whatever Qt flagged: the window gets it with the flag set.
        QKeyEvent again(QEvent::KeyPress, key->key(), key->modifiers(), key->nativeScanCode(), key->nativeVirtualKey(),
                        key->nativeModifiers(), key->text(), true, key->count());
        sending_ = true;
        QCoreApplication::sendEvent(watched, &again);
        sending_ = false;
        key->setAccepted(again.isAccepted());
        return true;
    }
    case QEvent::KeyRelease:
        // Windows' release of a repeat is not a release: the key is still down.
        if (key->isAutoRepeat()) {
            return false;
        }
        down_.remove(id);
        spent_.remove(id);
        decided_.remove(id);
        return false;
    default:
        return false;
    }
}

}  // namespace

void install_held_keys(QGuiApplication* app) {
    if (installed != nullptr) {
        return;
    }
    installed = new HeldKeys(app);
    app->installEventFilter(installed);
}

void held_keys_layer_changed() {
    if (installed != nullptr) {
        installed->layer_changed();
    }
}

}  // namespace pg
