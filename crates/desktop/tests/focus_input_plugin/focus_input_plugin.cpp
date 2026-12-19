#include <QCoreApplication>
#include <QFile>
#include <QGenericPlugin>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPointer>
#include <QQuickItem>
#include <QQuickWindow>
#include <QTimer>
#include <QWindow>

#include <functional>

namespace {

const QObject *qmlParent(const QObject *object)
{
    const auto visualParent = object->property("parentItem").value<QObject *>();
    return visualParent ? visualParent : object->parent();
}

// Every item of the window, by the visual tree. A view's delegates are not children of the view in the QObject tree, so a
// QObject search does not find the controls inside a row (a row's buttons, say).
QList<QObject *> windowObjects(const QWindow *window)
{
    QList<QObject *> out;
    const auto *quick = qobject_cast<const QQuickWindow *>(window);
    if (!quick || !quick->contentItem())
        return out;
    std::function<void(QQuickItem *)> walk = [&](QQuickItem *item) {
        out.append(item);
        for (QQuickItem *child : item->childItems())
            walk(child);
    };
    walk(quick->contentItem());
    return out;
}

Qt::Key keyFromName(const QString &name)
{
    static const QHash<QString, Qt::Key> keys = {
        {"Space", Qt::Key_Space}, {"Escape", Qt::Key_Escape}, {"Return", Qt::Key_Return},
        {"Enter", Qt::Key_Enter}, {"Tab", Qt::Key_Tab}, {"Backtab", Qt::Key_Backtab},
        {"Left", Qt::Key_Left}, {"Right", Qt::Key_Right}, {"Up", Qt::Key_Up}, {"Down", Qt::Key_Down},
        {"Home", Qt::Key_Home}, {"End", Qt::Key_End}, {"PageUp", Qt::Key_PageUp},
        {"PageDown", Qt::Key_PageDown}, {"Delete", Qt::Key_Delete}, {"Backspace", Qt::Key_Backspace},
        {"F", Qt::Key_F}, {"N", Qt::Key_N}, {"L", Qt::Key_L}, {"D", Qt::Key_D},
        {"J", Qt::Key_J}, {"K", Qt::Key_K}, {"1", Qt::Key_1}, {"2", Qt::Key_2},
        {"3", Qt::Key_3}, {"4", Qt::Key_4}, {"5", Qt::Key_5}, {"6", Qt::Key_6},
        {"7", Qt::Key_7}, {"8", Qt::Key_8}, {"9", Qt::Key_9}, {"0", Qt::Key_0},
        // A modifier key as its own event: press it with its modifier, release it with none, so a chord can lose its
        // modifier while its main key is still held (F42).
        {"Shift", Qt::Key_Shift}, {"Control", Qt::Key_Control}, {"Alt", Qt::Key_Alt}, {"Meta", Qt::Key_Meta},
    };
    return keys.value(name, Qt::Key_unknown);
}

Qt::KeyboardModifiers modifiersFromJson(const QJsonArray &values)
{
    Qt::KeyboardModifiers modifiers;
    for (const auto &value : values) {
        const auto name = value.toString();
        if (name == "Shift") modifiers |= Qt::ShiftModifier;
        else if (name == "Control") modifiers |= Qt::ControlModifier;
        else if (name == "Alt") modifiers |= Qt::AltModifier;
        else if (name == "Meta") modifiers |= Qt::MetaModifier;
    }
    return modifiers;
}

class InputDriver final : public QObject
{
    Q_OBJECT
public:
    explicit InputDriver(const QString &specification)
        : QObject(nullptr)
    {
        // Load once and keep a stable log file for the runner to inspect.
        QFile input(specification);
        if (input.open(QIODevice::ReadOnly))
            events = QJsonDocument::fromJson(input.readAll()).array();
        log.setFileName(qEnvironmentVariable("PG_FOCUS_EVENT_LOG"));
        (void)log.open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text);
        timer.setInterval(20);
        connect(&timer, &QTimer::timeout, this, [this] { step(); });
        timer.start();
    }

private:
    void step()
    {
        if (cursor >= events.size()) {
            timer.stop();
            return;
        }
        const auto object = events.at(cursor++).toObject();
        const QString type = object.value("type").toString();
        if (type == "wait") {
            timer.start(qMax(1, object.value("ms").toInt(100)));
            return;
        }
        QWindow *window = QGuiApplication::focusWindow();
        if (!window) {
            for (QWindow *candidate : QGuiApplication::topLevelWindows()) {
                if (candidate->isVisible()) {
                    window = candidate;
                    if (candidate->isActive()) break;
                }
            }
        }
        if (!window) {
            --cursor;
            timer.start(100);
            return;
        }
        QPointer<QWindow> guarded(window);
        if (type == "observe") {
            writeLog(object, window);
            return;
        } else if (type == "key") {
            const auto key = keyFromName(object.value("key").toString());
            const auto action = object.value("action").toString();
            const auto eventType = action == "release" ? QEvent::KeyRelease : QEvent::KeyPress;
            const auto text = object.value("text").toString();
            QKeyEvent event(eventType, key, modifiersFromJson(object.value("modifiers").toArray()),
                            object.value("scanCode").toInt(), 0, 0, text,
                            object.value("repeat").toBool(), 1);
            QCoreApplication::sendEvent(window, &event);
        } else if (type == "mouse") {
            const QPointF point(object.value("x").toDouble(), object.value("y").toDouble());
            const bool press = object.value("action").toString() == "press";
            const auto button = object.value("button").toString() == "right" ? Qt::RightButton : Qt::LeftButton;
            QMouseEvent event(press ? QEvent::MouseButtonPress : QEvent::MouseButtonRelease,
                              point, point, point, press ? button : Qt::NoButton,
                              press ? button : Qt::NoButton, modifiersFromJson(object.value("modifiers").toArray()));
            QCoreApplication::sendEvent(window, &event);
        }
        QTimer::singleShot(0, this, [this, object, guarded] { writeLog(object, guarded); });
    }

    void writeLog(const QJsonObject &event, const QWindow *window)
    {
        if (!log.isOpen()) return;
        QJsonObject record = event;
        const QObject *focus = window ? window->focusObject() : nullptr;
        if (focus) {
            record.insert("focusObject", focus->objectName());
            record.insert("focusActive", focus->property("activeFocus").toBool());
            record.insert("focusVisible", focus->property("visible").toBool());
            record.insert("focusEnabled", focus->property("enabled").toBool());
        } else {
            record.insert("focusObject", QJsonValue::Null);
        }
        QJsonArray activeFocusItems;
        QList<const QObject *> activeFocusObjects;
        if (window) {
            const auto children = windowObjects(window);
            for (const QObject *child : children) {
                if (!child->property("activeFocus").toBool()) continue;
                activeFocusObjects.append(child);
                QJsonObject item;
                item.insert("name", child->objectName());
                item.insert("class", QString::fromLatin1(child->metaObject()->className()));
                item.insert("visible", child->property("visible").toBool());
                item.insert("enabled", child->property("enabled").toBool());
                item.insert("focus", child->property("focus").toBool());
                activeFocusItems.append(item);
            }
        }
        record.insert("activeFocusItems", activeFocusItems);
        QJsonArray focusLeaves;
        for (const QObject *candidate : activeFocusObjects) {
            bool hasFocusedChild = false;
            for (const QObject *other : activeFocusObjects) {
                for (auto parent = qmlParent(other); parent; parent = qmlParent(parent)) {
                    if (parent == candidate) {
                        hasFocusedChild = true;
                        break;
                    }
                }
                if (hasFocusedChild) break;
            }
            if (!hasFocusedChild) focusLeaves.append(candidate->objectName());
        }
        record.insert("focusLeaves", focusLeaves);
        // An observe may name the properties to read: {"read": [{"name": objectName, "property": p}]} logs each value of the
        // first item with that objectName (a state the focus does not show: a current row, a count, a flag).
        if (event.value("read").isArray() && window) {
            // Both trees: the visual one reaches a view's delegates, the QObject one reaches items under an overlay.
            QList<QObject *> children = windowObjects(window);
            children += window->findChildren<QObject *>();
            QJsonArray reads;
            for (const auto &entry : event.value("read").toArray()) {
                const QJsonObject want = entry.toObject();
                const QString name = want.value("name").toString();
                const QByteArray property = want.value("property").toString().toLatin1();
                QJsonObject read;
                read.insert("name", name);
                read.insert("property", QString::fromLatin1(property));
                for (const QObject *child : children) {
                    if (child->objectName() != name) continue;
                    read.insert("value", QJsonValue::fromVariant(child->property(property.constData())));
                    break;
                }
                reads.append(read);
            }
            record.insert("read", reads);
        }
        log.write(QJsonDocument(record).toJson(QJsonDocument::Compact));
        log.write("\n");
        log.flush();
    }

    QJsonArray events;
    int cursor = 0;
    QFile log;
    QTimer timer;
};

class FocusInputPlugin final : public QGenericPlugin
{
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QGenericPluginFactoryInterface_iid FILE "focus_input_plugin.json")
public:
    QObject *create(const QString &key, const QString &specification) override
    {
        return key.compare("focusledger", Qt::CaseInsensitive) == 0 ? new InputDriver(specification) : nullptr;
    }
};

} // namespace

#include "focus_input_plugin.moc"
