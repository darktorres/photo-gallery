"""The one Rust reader (tools/rustsrc.py): the comment and literal mask, and the cut of the test items."""

import unittest

import rustsrc


class Mask(unittest.TestCase):
    def test_a_double_slash_inside_a_string_is_not_a_comment(self):
        masked = rustsrc.mask('let u = "http://x"; let v = 1;')
        self.assertNotIn("http", masked)
        self.assertIn("let v = 1;", masked)

    def test_a_line_comment_is_blanked_to_its_newline(self):
        masked = rustsrc.mask("let a = 1; // gone\nlet b = 2;")
        self.assertNotIn("gone", masked)
        self.assertEqual(masked.count("\n"), 1)
        self.assertIn("let b = 2;", masked)

    def test_raw_strings_keep_quotes_and_slashes_inside(self):
        masked = rustsrc.mask('let r = r#"a " b // c"#; let k = 2;')
        self.assertNotIn("//", masked)
        self.assertNotIn('a " b', masked)
        self.assertIn("let k = 2;", masked)

    def test_byte_and_c_raw_strings_are_literals(self):
        masked = rustsrc.mask('let x = br"{ // }"; let y = cr#"q"#; let z = 3;')
        self.assertNotIn("{", masked)
        self.assertIn("let z = 3;", masked)

    def test_a_brace_in_a_char_literal_is_not_code(self):
        masked = rustsrc.mask("let c = '{'; let d = '\\'';")
        self.assertNotIn("{", masked)
        self.assertIn("let d =", masked)

    def test_a_lifetime_is_code(self):
        text = "fn f<'a>(x: &'a str) -> &'a str { x }\n"
        self.assertEqual(rustsrc.mask(text), text)

    def test_nested_block_comments_end_at_the_outer_close(self):
        masked = rustsrc.mask("/* a /* b */ still comment */ let x = 1;")
        self.assertNotIn("still", masked)
        self.assertIn("let x = 1;", masked)

    def test_keep_literals_blanks_only_the_comments(self):
        masked = rustsrc.mask('extern "system" { } // "C"', keep_literals=True)
        self.assertIn('"system"', masked)
        self.assertNotIn("C", masked)

    def test_the_length_and_the_lines_are_kept(self):
        text = 'a("x\ny"); // c\n/* d\n */ b'
        masked = rustsrc.mask(text)
        self.assertEqual(len(masked), len(text))
        self.assertEqual(masked.count("\n"), text.count("\n"))


class TestItems(unittest.TestCase):
    def test_a_test_fn_in_the_middle_of_a_file_does_not_hide_the_code_after_it(self):
        text = "fn a() {}\n#[cfg(test)]\nfn t() {\n    let x = 1;\n}\nfn b() {}\n"
        split = rustsrc.split_tests(text)
        self.assertIn("fn a()", split.production)
        self.assertIn("fn b()", split.production)
        self.assertNotIn("let x", split.production)
        self.assertIn("let x = 1;", split.tests)
        self.assertEqual(split.production.count("\n"), text.count("\n"))

    def test_a_test_only_field_ends_at_its_comma(self):
        text = "struct S {\n    a: u8,\n    #[cfg(test)]\n    t: HashMap<u8, u8>,\n    b: Vec<(u8, u8)>,\n}\n"
        split = rustsrc.split_tests(text)
        self.assertIn("a: u8", split.production)
        self.assertIn("b: Vec<(u8, u8)>", split.production)
        self.assertNotIn("t: HashMap", split.production)

    def test_a_byte_array_in_a_test_signature_does_not_end_the_item_early(self):
        text = "#[cfg(test)]\nfn t(x: [u8; 4]) -> u8 {\n    0\n}\nfn after() {}\n"
        split = rustsrc.split_tests(text)
        self.assertNotIn("fn t", split.production)
        self.assertIn("fn after()", split.production)

    def test_a_test_match_arm_ends_at_its_comma(self):
        text = "match v {\n    1 => a(),\n    #[cfg(test)]\n    2 => b(),\n    _ => c(),\n}\n"
        split = rustsrc.split_tests(text)
        self.assertIn("1 => a()", split.production)
        self.assertIn("_ => c()", split.production)
        self.assertNotIn("b()", split.production)

    def test_a_brace_in_a_char_literal_does_not_end_a_test_item(self):
        text = "#[cfg(test)]\nfn t() { let c = '{'; }\nfn after() {}\n"
        split = rustsrc.split_tests(text)
        self.assertIn("fn after()", split.production)

    def test_an_attribute_inside_a_string_is_not_a_test_item(self):
        text = 'let s = "#[cfg(test)]";\nfn after() {}\n'
        self.assertIn("fn after()", rustsrc.split_tests(text).production)

    def test_all_test_in_the_cfg_counts(self):
        text = '#[cfg(all(test, feature = "x"))]\nmod tests {\n    fn t() {}\n}\nfn after() {}\n'
        split = rustsrc.split_tests(text)
        self.assertNotIn("fn t", split.production)
        self.assertIn("fn after()", split.production)

    def test_a_mod_file_declared_by_a_test_item_is_reported(self):
        split = rustsrc.split_tests("#[cfg(test)]\nmod tests;\nfn a() {}\n")
        self.assertEqual(split.test_mods, frozenset({"tests"}))
        self.assertIn("fn a()", split.production)

    def test_a_file_level_test_attribute_makes_the_file_test_code(self):
        split = rustsrc.split_tests("#![cfg(test)]\nfn x() {}\n")
        self.assertTrue(split.test_file)
        self.assertNotIn("fn x", split.production)
        self.assertIn("fn x", split.tests)

    def test_a_file_without_test_items_is_all_production(self):
        text = "fn a() {}\n"
        split = rustsrc.split_tests(text)
        self.assertEqual(split.production, text)
        self.assertEqual(split.tests.strip(), "")
        self.assertFalse(split.test_file)

    def test_keep_literals_keeps_the_text_of_literals_in_both_parts(self):
        text = 'fn a() { let s = "PG_HOME"; }\n#[cfg(test)]\nfn t() {}\n'
        split = rustsrc.split_tests(text, keep_literals=True)
        self.assertIn('"PG_HOME"', split.production)


if __name__ == "__main__":
    unittest.main()
