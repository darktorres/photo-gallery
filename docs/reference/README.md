# Reference

Files here hold facts that stay true: measurements, how the system behaves, and decisions already made. A file
goes here only when it has no tasks. Plans stay in [`docs/plans/`](../plans/), what is known for the web client in [`docs/webclient/`](../webclient/), and
sources (papers, the references ledger) stay in [`research/`](../research/).

- [STORAGE.md](STORAGE.md): drive kinds, file systems that are refused, and file identity on Linux.
- [LANES.md](LANES.md): how the background job shares the physical disks, its totals and progress, and the numbered decisions that code cites.
- [FIRST_IMPORT.md](FIRST_IMPORT.md): what makes the first scan of a large folder fast, what each part saved, and the letters that code cites.
- [CATALOG_MODEL.md](CATALOG_MODEL.md): what a file, a link, a folder and a volume are in the catalog, and the rules their writers keep.
- [WINDOW.md](WINDOW.md): who has the keyboard in the window, how that is built, and the rules of its look. Comments cite it as "plan 2.1", "F19" or "D3".
- [NTFS.md](NTFS.md): what NTFS and Windows do with file numbers, listings, cloud files, the journal and the drive's own table, as measured.
- [VALUE_PROVENANCE.md](VALUE_PROVENANCE.md): which input isn't trusted, what must never happen, and why types check it.
- [DATABASE.md](DATABASE.md): why the catalog is in SQLite, the other engines looked at, what can hold text and picture search, and how fast a catalog can be built.
- [NAMES.md](NAMES.md): when two names are one name, the key they are sorted and looked up by, and what NTFS does.
- [HEAP_PROFILE.md](HEAP_PROFILE.md): heap totals of the scan, the import and the passes, before and after three rounds of
  fixes (dhat, 2026-11-01 and 2026-11-02). The profiles are no longer on disk.
- [IO.md](IO.md): measured HDD read orders and buffer sizes for the import, how paths over 260 characters are handled, and how folders with dots or spaces at the end of their names are handled.
- [START_PROFILE.md](START_PROFILE.md): where the app start goes, thread by thread, and the startup before and after the thumbnail cache changes.
- [REVERSE_SEARCH.md](REVERSE_SEARCH.md): Yandex reverse image search: what the results contain, why a plain HTTP client gets fewer, and what the port reads, with its open questions.
- [NOTIFICATIONS_DESIGN.md](NOTIFICATIONS_DESIGN.md): the notifications plan as built (`e634c83`), with the decisions taken after it at the top.
- [REFACTOR_DESIGN.md](REFACTOR_DESIGN.md): the crate refactor as built: the design decisions, where the build differs from the first plan, and the names to reuse.
- [PROFILING.md](PROFILING.md): how the app's CPU and heap cost is measured (the tools, the callgrind benches and the
  budgets), and the measurements: the start, the library scan, `analyze` and `thumbs::make`.
- [LOGGING.md](LOGGING.md): the always-on run log: the pipeline (emitters, subscriber, watchdog, file layers), the record
  and its limits, levels and targets, `PG_LOG`, the old-to-new span names, the field registry, reading a run file with
  `pg-driver log`, privacy, retention, and taking a process dump when a `busy-quiet` warn names no code.
