// A stub of the library panel's path rows (crates/desktop-library/src/path_rows.rs): a ListModel with the `path` role, and
// `setPaths`, which brings the rows in step with a list of paths the way the model does: a path that stays keeps its row
// (moved, not made again), and the others are inserted or removed. The model's own changes are checked in Rust (path_rows.rs).
import QtQuick

ListModel {
    function setPaths(want) {
        for (let i = 0; i < want.length; i++) {
            if (i < count && get(i).path === want[i])
                continue;
            let found = -1;
            for (let j = i + 1; j < count; j++) {
                if (get(j).path === want[i]) {
                    found = j;
                    break;
                }
            }
            if (found >= 0)
                move(found, i, 1);
            else
                insert(i, {
                    path: want[i]
                });
        }
        while (count > want.length)
            remove(count - 1);
    }
}
