// A folder tree for the QML tests. The rows are a ListModel of the visible folders, as the desktop's FolderModel shows them;
// `setTree` gives the whole tree (`all`, in pre-order, each {key, name, kind, depth, parent}, with the parent's key or "")
// and shows it closed. `toggle` opens or closes a folder as the desktop does: the rows under it are inserted or removed,
// so the view's signals say what changed. The keys of rows and the listed folder work by the folders' keys, as the desktop's
// do. Page-level tests get the empty tree.
import QtQuick

ListModel {
    id: stub
    property bool failed: false
    // The whole tree, and the folders open in it (by key).
    property var all: []
    property var open: ({})
    // The listed folder's key ("" for none).
    property string listed: ""
    signal loaded(bool failed)
    signal treePlaced(int row, bool reveal)

    function setTree(nodes) {
        all = nodes;
        open = {};
        clear();
        const shown = shownUnder("");
        for (let i = 0; i < shown.length; i++)
            append(rowFor(shown[i]));
    }

    // The nodes under `key` that show, in order: a folder's children, and under each open one, its shown children.
    function shownUnder(key) {
        let out = [];
        for (const n of all) {
            if (n.parent !== key)
                continue;
            out.push(n);
            if (open[n.key])
                out = out.concat(shownUnder(n.key));
        }
        return out;
    }

    function hasChildren(key) {
        return all.some(n => n.parent === key);
    }

    function parentOf(key) {
        const n = all.find(x => x.key === key);
        return n ? n.parent : "";
    }

    function rowFor(n) {
        return {
            key: n.key,
            name: n.name,
            depth: n.depth,
            expandable: hasChildren(n.key),
            expanded: !!open[n.key],
            total: 1,
            drives: "",
            merged: false,
            kind: n.kind
        };
    }

    function reload() {
    }
    function treeLoaded() {
    }
    function revealTree() {
    }
    function revealListing(first) {
        return -1;
    }
    function listedKnown() {
        return false;
    }
    function currentRowOf(row) {
        return -1;
    }

    function toggle(row) {
        if (row < 0 || row >= count)
            return;
        const key = get(row).key;
        if (!hasChildren(key))
            return;
        if (open[key]) {
            let below = 0;
            while (row + 1 + below < count && get(row + 1 + below).depth > get(row).depth)
                below++;
            open[key] = false;
            if (below > 0)
                remove(row + 1, below);
            setProperty(row, "expanded", false);
        } else {
            open[key] = true;
            const under = shownUnder(key);
            for (let i = 0; i < under.length; i++)
                insert(row + 1 + i, rowFor(under[i]));
            setProperty(row, "expanded", true);
        }
    }

    // The folders above a row, outermost first: each the nearest row above that is shallower.
    function pinnedRows(row) {
        const out = [];
        if (row < 0 || row >= count)
            return out;
        let depth = get(row).depth;
        for (let r = row - 1; r >= 0 && depth > 0; r--) {
            const d = get(r).depth;
            if (d < depth) {
                out.unshift(r);
                depth = d;
            }
        }
        return out;
    }

    function pinnedNames(row) {
        return pinnedRows(row).map(r => get(r).name);
    }

    // The row a row's folder is in: the nearest row above it that is shallower, -1 for a top-level row.
    function parentRow(row) {
        const pinned = pinnedRows(row);
        return pinned.length > 0 ? pinned[pinned.length - 1] : -1;
    }

    // Whether `ancestor` is one of the rows `row` sits in.
    function isAncestorRow(ancestor, row) {
        return pinnedRows(row).indexOf(ancestor) >= 0;
    }

    function toggleOpens(row) {
        if (row < 0 || row >= count)
            return false;
        const key = get(row).key;
        return hasChildren(key) && !open[key];
    }

    function toggleCloses(row) {
        if (row < 0 || row >= count)
            return false;
        const key = get(row).key;
        return hasChildren(key) && !!open[key];
    }

    // The listed folder's row, or the nearest folder above it that shows.
    function listedRow() {
        let key = listed;
        while (key !== "") {
            for (let r = 0; r < count; r++) {
                if (get(r).key === key)
                    return r;
            }
            key = parentOf(key);
        }
        return -1;
    }

    function keyOfRow(row) {
        return row >= 0 && row < count ? get(row).key : "";
    }

    function rowOfKey(key) {
        if (key === "")
            return -1;
        for (let r = 0; r < count; r++) {
            if (get(r).key === key)
                return r;
        }
        return -1;
    }
}
