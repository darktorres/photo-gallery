# Names: when two are the same, and their key

A name has three sides, and the code keeps them apart (D1, `crates/model/src/rules.rs`):

- **Identity** is its exact bytes. Names are stored as WTF-8 bytes (`crates/model/src/name.rs`), so a Windows name with half a character pair, or a Linux name that is no valid text, is kept as it is. Pairing, and the last check of every lookup, compare the bytes.
- **Equivalence,** whether two names are one name, is the drive's rule (`PathRules`): on Windows NTFS's comparison in upper case, on Linux the exact bytes, so `IMG.jpg` and `img.jpg` are two files there.
- **Order** is that of the equivalence key's bytes today. RM29 of the [roadmap](../ROADMAP.md) changes the order that is shown, not what counts as one name.

## The key

`path_name_key(name)` is a function that every catalog connection registers. The index `links_mn (mid, missing, path_name_key(name))` holds the key, and the table holds the name once.

- **Windows.** Each character goes through a table of upper-case letters that is part of the app (`crates/model/src/upcase.rs`, made by `tools/gen_upcase.py`). It is not Windows' own function, which changes with its version and doesn't exist on Linux, nor the drive's table, which can't be read without administrator rights, nor Rust's, which changes with the compiler.
- **Linux.** The key is the name's bytes.
- **Folders** use the same rule for each part of their path.
- **A changed table** makes every key and the index wrong until they are made again. SQLite then treats the index as damaged. So the catalog stores the table's fingerprint (`key_version`).
- **A connection without the function** can read, and can use the index's first two columns. It can't write links, run `integrity_check` or `REINDEX`; `quick_check` works.
- **In SQL** `name = ?` compares bytes. A lookup asks the index for the key and then compares the name. `||` on two blobs gives text, which never equals a blob, so keys are made in Rust.

## What NTFS does

Tried on Windows 10 (19045), 2026-11-26: for every character of the first plane a file was made in one folder, and a refused one named the character it is the same as. 973 characters have a partner. The rule that gives exactly these is the upper case of **Unicode 5.1, kept only where the lower case of the result is the character again**. So `σ` and `ς`, `İ` and `i̇`, `ß` and `ẞ`, `ı` and `I`, and `µ` and `Μ` are two names each, and
so are all pairs that later versions of Unicode added. A drive formatted by another Windows may have another table.

## What it costs

- The index with the function took 0.99 times as long as one with the exact name for 100,000 inserts, and 1.23 times for 200,000 lookups (`crates/catalog/examples/name_index_probe.rs`).
- On 715,152 real names the order changed for 68 neighbours against lower case, each with an underscore, which now comes after the letters.

**Refused:**

| | Why |
|---|---|
| `NOCASE`, `lower()` | They know only ASCII |
| A collation (`COLLATE`) with names as text | Names that are no valid text can't be stored so, and the binding would change them into others |
| The key in a column of its own | It took 40% more room for the name and its index, and twice as much on Linux. RM29 asks a measurement first |
| Rust's own rules for upper and lower case | They change with the compiler |
| One index for a file's identity and for the order on the drive | Every lookup by identity would go through the whole drive |
