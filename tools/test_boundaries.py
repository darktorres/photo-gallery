"""The checks of `boundaries.py` that take a file's text: the one-public-path rule (`check_public_paths`), the re-export
rule (`check_reexports`), the environment reads (`check_env`), the foreign-function blocks of the platform rule
(`check_platform`), the subscriber's use (`check_subscriber`), the logging pipeline's runtime calls (`check_pg_log_calls`),
the standard streams (`check_stdio`) and the sizes' units (`check_sizes`, `check_cache_sizes`)."""

import unittest

import boundaries
from pgtools import REPO

LIB = REPO / "crates" / "demo" / "src" / "lib.rs"


def failures(text):
    return boundaries.check_public_paths({LIB: text})


def reexport_failures(text, path=LIB):
    return boundaries.check_reexports({path: text})


class CrossCrateReexports(unittest.TestCase):
    def test_a_pub_use_of_another_crate_is_not_allowed(self):
        self.assertEqual(len(reexport_failures("pub use pg_model::ids::FileId;\n")), 1)

    def test_a_pub_use_of_another_crate_is_not_allowed_in_any_file(self):
        other = REPO / "crates" / "demo" / "src" / "other.rs"
        self.assertEqual(len(reexport_failures("pub use pg_model::ids::FileId;\n", other)), 1)

    def test_a_pub_use_of_a_child_module_is_fine(self):
        self.assertEqual(reexport_failures("pub mod a;\npub use a::X;\n"), [])


class ReexportVisibilities(unittest.TestCase):
    def test_a_crate_visible_reexport_through_crate_is_not_allowed(self):
        self.assertEqual(len(reexport_failures("pub(crate) use crate::a::X;\n")), 1)

    def test_a_super_visible_reexport_through_super_is_not_allowed(self):
        self.assertEqual(len(reexport_failures("pub(super) use super::x::Y;\n")), 1)

    def test_a_crate_visible_reexport_of_a_child_module_is_fine(self):
        self.assertEqual(reexport_failures("mod a;\npub(crate) use a::X;\n"), [])

    def test_a_single_name_macro_reexport_of_the_same_file_is_fine(self):
        self.assertEqual(reexport_failures("macro_rules! m {\n    () => {};\n}\npub(crate) use m;\n"), [])

    def test_a_single_name_reexport_that_is_not_a_macro_of_the_file_is_not_allowed(self):
        self.assertEqual(len(reexport_failures("pub(crate) use other;\n")), 1)

    def test_a_private_use_is_not_a_reexport(self):
        self.assertEqual(reexport_failures("use crate::a::X;\n"), [])


class PublicPaths(unittest.TestCase):
    def test_a_root_reexport_from_a_pub_mod_is_a_second_path(self):
        self.assertEqual(len(failures("pub mod a;\npub use a::X;\n")), 1)

    def test_a_multi_line_reexport_from_a_pub_mod_is_caught(self):
        self.assertEqual(len(failures("pub mod a;\npub use a::{\n    B,\n    C,\n};\n")), 1)

    def test_a_self_path_reexport_from_a_pub_mod_is_caught(self):
        self.assertEqual(len(failures("pub mod a;\npub use self::a::*;\n")), 1)

    def test_a_reexport_from_a_private_mod_is_fine(self):
        self.assertEqual(failures("mod a;\npub use a::X;\n"), [])

    def test_a_reexport_from_a_pub_crate_mod_is_fine(self):
        self.assertEqual(failures("pub(crate) mod a;\npub use a::X;\n"), [])

    def test_a_root_reexport_from_pub_mod_fault_is_a_second_path(self):
        self.assertEqual(len(failures("pub mod fault;\npub use fault::X;\n")), 1)

    def test_only_crate_roots_are_checked(self):
        text = "pub mod a;\npub use a::X;\n"
        self.assertEqual(boundaries.check_public_paths({REPO / "crates" / "demo" / "src" / "other.rs": text}), [])


ENV_OK = "pub fn process(name: &str) -> Option<OsString> {\n    std::env::var_os(name)\n}\n"


class EnvironmentReads(unittest.TestCase):
    def failures(self, path, text):
        return boundaries.check_env({path: text})

    def test_a_build_script_may_read_the_environment(self):
        build = REPO / "crates" / "demo" / "build.rs"
        self.assertEqual(self.failures(build, 'fn main() { let _ = std::env::var("CARGO_CFG_TARGET_OS"); }\n'), [])

    def test_a_build_module_in_src_may_not(self):
        module = REPO / "crates" / "demo" / "src" / "build.rs"
        self.assertEqual(len(self.failures(module, 'fn f() { let _ = std::env::var("PG_HOME"); }\n')), 1)

    def test_any_other_file_may_not(self):
        lib = REPO / "crates" / "demo" / "src" / "lib.rs"
        self.assertEqual(len(self.failures(lib, 'fn f() { let _ = std::env::var("PG_HOME"); }\n')), 1)

    def test_the_registry_reads_inside_its_one_function_only(self):
        env = REPO / "crates" / "env" / "src" / "lib.rs"
        self.assertEqual(self.failures(env, ENV_OK), [])

    def test_the_one_write_of_the_environment_is_inside_set_only(self):
        qt_env = REPO / "crates" / "platform" / "src" / "qt_env.rs"
        write = "unsafe fn set(name: &str, value: &str) {\n    std::env::set_var(name, value)\n}\n"
        self.assertEqual(self.failures(qt_env, write), [])
        self.assertEqual(len(self.failures(qt_env, write + 'fn other() {\n    std::env::set_var("A", "B");\n}\n')), 1)

    def test_a_stray_read_in_the_registry_file_fails(self):
        env = REPO / "crates" / "env" / "src" / "lib.rs"
        stray = ENV_OK + 'fn other() {\n    let _ = std::env::var_os("PG_HOME");\n}\n'
        self.assertEqual(len(self.failures(env, stray)), 1)

    def test_a_drifted_reader_header_fails(self):
        env = REPO / "crates" / "env" / "src" / "lib.rs"
        self.assertEqual(len(self.failures(env, "fn unrelated() {}\n")), 1)


class ForeignBlocks(unittest.TestCase):
    def failures(self, path, text):
        return boundaries.check_platform({path: text})

    def test_a_system_block_outside_the_allowed_crates_fails(self):
        lib = REPO / "crates" / "demo" / "src" / "lib.rs"
        self.assertEqual(len(self.failures(lib, 'unsafe extern "system" {\n    fn GetTickCount() -> u32;\n}\n')), 1)

    def test_a_c_block_outside_the_allowed_crates_fails(self):
        lib = REPO / "crates" / "demo" / "src" / "lib.rs"
        self.assertEqual(len(self.failures(lib, 'extern "C" {\n    fn abs(x: i32) -> i32;\n}\n')), 1)

    def test_a_block_in_an_allowed_crate_is_fine(self):
        for name in ("platform", "trace", "video", "desktop"):
            ffi = REPO / "crates" / name / "src" / "ffi.rs"
            self.assertEqual(self.failures(ffi, 'unsafe extern "C" {\n    fn f();\n}\n'), [], name)

    def test_a_cxx_qt_bridge_is_not_a_foreign_block(self):
        lib = REPO / "crates" / "demo" / "src" / "lib.rs"
        self.assertEqual(self.failures(lib, 'unsafe extern "C++" {\n    include!("bridge.h");\n}\n'), [])


class SubscriberUse(unittest.TestCase):
    def failures(self, path, text):
        return boundaries.check_subscriber({path: text})

    def test_the_subscriber_crates_may_use_it(self):
        for name in ("span", "log", "testkit"):
            path = REPO / "crates" / name / "src" / "lib.rs"
            self.assertEqual(self.failures(path, "use tracing_subscriber::registry::Registry;\n"), [], name)

    def test_an_emitting_crate_may_not(self):
        self.assertEqual(len(self.failures(LIB, "use tracing_subscriber::EnvFilter;\n")), 1)

    def test_a_crate_named_like_the_subscriber_is_not_the_subscriber(self):
        self.assertEqual(self.failures(LIB, "use my_tracing_subscriber_utils::X;\n"), [])


class LoggingRuntimeCalls(unittest.TestCase):
    def failures(self, path, text):
        return boundaries.check_pg_log_calls({path: text})

    def test_an_entry_point_may_start_the_log(self):
        main = REPO / "crates" / "driver" / "src" / "main.rs"
        self.assertEqual(self.failures(main, 'fn main() {\n    pg_log::pipeline::install("x", Attach::Now);\n}\n'), [])

    def test_a_library_may_not_attach_the_log(self):
        self.assertEqual(len(self.failures(LIB, "fn f(home: &Path) {\n    let _ = pg_log::pipeline::attach(home);\n}\n")), 1)

    def test_every_runtime_call_is_named(self):
        for call in (
            "install_with_console",
            "install_with_stderr",
            "install",
            "shutdown",
            "on_panic",
            "set_filter",
            "session_end_died",
        ):
            text = f"fn f() {{\n    pg_log::pipeline::{call}();\n}}\n"
            self.assertEqual(len(self.failures(LIB, text)), 1, call)

    def test_reading_the_log_is_not_a_runtime_call(self):
        text = "use pg_log::pipeline::{read, summary};\nfn f() {\n    let _ = pg_log::pipeline::read::tail(path);\n}\n"
        self.assertEqual(self.failures(LIB, text), [])

    def test_a_function_value_and_a_turbofish_call_are_calls(self):
        for code in ("set_exit_hook(pg_log::shutdown)", "pg_log::pipeline::attach::<&Path>(home)"):
            self.assertEqual(len(self.failures(LIB, f"fn f() {{\n    {code};\n}}\n")), 1, code)

    def test_an_import_that_lets_a_short_call_pass_is_refused(self):
        for tree in (
            "pg_log::shutdown",
            "::pg_log::shutdown",
            "pg_log::pipeline::shutdown as stop",
            "pg_log::pipeline::{read, install}",
            "pg_log::{pipeline::{\n    read,\n    attach as begin,\n}}",
            "{std::fmt, pg_log::pipeline::attach}",
            "pg_log::pipeline",
            "pg_log::pipeline as log",
            "pg_log::pipeline::{self, read}",
            "pg_log::pipeline::*",
            "pg_log::*",
            "pg_log as log",
        ):
            self.assertEqual(len(self.failures(LIB, f"use {tree};\n")), 1, tree)

    def test_an_import_that_starts_nothing_is_allowed(self):
        for tree in (
            "pg_log::pipeline::Attach",
            "pg_log::pipeline::{read, summary::{self, Summary}}",
            "pg_log::pipeline::read::*",
            "other::pipeline::install",
        ):
            self.assertEqual(self.failures(LIB, f"use {tree};\n"), [], tree)

    def test_a_record_target_named_like_a_call_is_not_a_call(self):
        text = 'fn f() {\n    Record::new(Kind::Event, Level::Warn, "pg_log::install", "x");\n}\n'
        self.assertEqual(self.failures(LIB, text), [])

    def test_every_listed_caller_exists(self):
        for key in boundaries.PG_LOG_CALLERS:
            self.assertTrue((REPO / key).is_file(), key)


class StandardStreams(unittest.TestCase):
    def failures(self, path, text):
        return boundaries.check_stdio({path: text})

    def test_an_owner_may_write_its_stream(self):
        main = REPO / "crates" / "driver" / "src" / "main.rs"
        self.assertEqual(self.failures(main, "let mut err = io::stderr().lock();\n"), [])

    def test_a_library_may_not_write_stderr(self):
        self.assertEqual(len(self.failures(LIB, 'fn f() {\n    let _ = writeln!(std::io::stderr(), "x");\n}\n')), 1)

    def test_a_bare_stdout_call_counts(self):
        self.assertEqual(len(self.failures(LIB, "use std::io::stdout;\nfn f() {\n    let _ = stdout();\n}\n")), 1)

    def test_a_lock_or_a_read_of_stdin_is_not_a_stream_call(self):
        self.assertEqual(self.failures(LIB, "fn f() {\n    let _ = lock_stdout();\n    let _ = io::stdin().lock();\n}\n"), [])

    def test_every_owner_exists(self):
        for key in boundaries.STDIO_OWNERS:
            self.assertTrue((REPO / key).is_file(), key)


class Sizes(unittest.TestCase):
    def failures(self, line, allowed=(), path=LIB):
        return boundaries.check_sizes({path: line + "\n"}, allowed)

    def test_a_size_in_the_units_is_fine(self):
        for line in ("const A: u64 = 4 * u64::MIB;", "let mib = size(bytes) / f64::MIB;", "file.take(16 * u64::KIB)"):
            self.assertEqual(self.failures(line), [], line)

    def test_every_other_form_of_a_size_fails(self):
        for line in (
            "const A: u64 = 4 << 20;",
            "let a = 1u64 << 30;",
            "let a = 1_i64<<30;",
            "let a = sums(1 << 24);",
            "let mb = bytes >> 20;",
            "const A: usize = 64 * 1024;",
            "const A: usize = 1024 * 1024;",
            "let a = 1_024 * 4;",
            "let a = kib.saturating_mul(1024);",
            "let a = bytes / (1024.0 * 1024.0);",
            "let a = bytes / 1_048_576.0;",
            "let a = gib * 1_073_741_824;",
            "let a = 1048576;",
        ):
            self.assertEqual(len(self.failures(line)), 1, line)

    def test_other_numbers_are_fine(self):
        for line in (
            "const WINDOW: usize = 1_024;",
            "let a = [0u8; 1024];",
            "let key = (volume << 32) | id;",
            "self.0 ^= self.0 << 13;",
            "const JS_EXACT: u64 = 1 << 53;",
            "let flags = 1 << 5;",
            "let a = x * 10240;",
            "let a = n * 1_048_576_000;",
        ):
            self.assertEqual(self.failures(line), [], line)

    def test_a_unit_defined_in_another_file_fails(self):
        for line in ("const MIB: u64 = u64::MIB;", "pub(crate) const GB: usize = 1;", "    KIB = common.KIB"):
            self.assertEqual(len(self.failures(line)), 1, line)

    def test_the_units_own_files_may_define_them(self):
        for key in boundaries.UNIT_OWNERS:
            self.assertTrue((REPO / key).is_file(), key)
            self.assertEqual(self.failures("const MIB: u64 = 1024 * 1024;", path=REPO / key), [])

    def test_an_allowed_number_passes_and_a_stale_entry_fails(self):
        entry = boundaries.load_allowed_sizes("# a comment\n\ncrates/demo/src/lib.rs | z >> 30 | a bit mixer\n")
        self.assertEqual(self.failures("z = z ^ (z >> 30);", entry), [])
        self.assertEqual(len(self.failures("let z = 1;", entry)), 1)
        self.assertEqual(len(self.failures("z = z ^ (z >> 30);", entry, REPO / "crates" / "demo" / "src" / "b.rs")), 2)

    def test_an_entry_without_a_reason_is_refused(self):
        with self.assertRaises(SystemExit):
            boundaries.load_allowed_sizes("crates/demo/src/lib.rs | z >> 30\n")

    def test_only_pg_dbfile_names_the_cache_pragma(self):
        owner = REPO / boundaries.CACHE_OWNER
        self.assertTrue(owner.is_file())
        for line in (
            'conn.execute_batch("PRAGMA cache_size = -8192")?;',
            'conn.execute_batch(&format!("PRAGMA carried.cache_size = -{KIB};"))?;',
            'conn.pragma_update(None, "cache_size", 1)?;',
        ):
            self.assertEqual(len(boundaries.check_cache_sizes({LIB: line})), 1, line)
            self.assertEqual(boundaries.check_cache_sizes({owner: line}), [], line)
        for line in ("pg_dbfile::set_cache_size(&conn, bytes)?;", "// `PRAGMA cache_size` counts KiB", "role.cache_size()"):
            self.assertEqual(boundaries.check_cache_sizes({LIB: line}), [], line)

    def test_python_is_read_without_its_comments_and_strings(self):
        text = 'A = 1  # 4 * 1024\nB = "64 * 1024"\nC = f"{n / 1024} 1 << 20"\n"""1 <<\n20"""\nD = 2 << 20\n'
        code = boundaries.python_code(text)
        self.assertEqual(len(code), len(text))
        found = boundaries.check_sizes({REPO / "tools" / "demo.py": code}, ())
        self.assertEqual([f.split(" ")[0] for f in found], ["tools/demo.py:3:", "tools/demo.py:6:"])


if __name__ == "__main__":
    unittest.main()
