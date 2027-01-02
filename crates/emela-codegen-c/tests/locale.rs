//! The text of a Float does not depend on the locale of the process: host C code may call
//! `setlocale`, and `Float.to_string` and `Float.parse` still write and read `.`.
//!
//! The check is in C, because the locale is changed from C. It needs a locale whose decimal point
//! is a comma, which a system may not have: the test then checks nothing.

mod common;

use std::process::Command;
use std::time::Duration;

use common::{cc, out_dir, run_with_timeout};
use emela_codegen_c::{
    EMELA_H, EMELA_H_FILE, RUNTIME_C, RUNTIME_C_FILE, RUNTIME_H, RUNTIME_H_FILE,
};

/// What the C program prints when no locale with a comma is installed.
const NO_LOCALE: &str = "no locale with a comma\n";

const LOCALE_TEST: &str = r#"
#include <locale.h>
#include <stdio.h>
#include <string.h>

#include "emela_runtime.h"

static int failures = 0;

static void check_text(double x, const char *want) {
  em_ref s = em_float_to_string(x);
  if (EM_STR_LEN(s) != strlen(want) || memcmp(EM_STR_BYTES(s), want, strlen(want)) != 0) {
    fprintf(stderr, "to_string: expected %s, got %.*s\n", want, (int)EM_STR_LEN(s), EM_STR_BYTES(s));
    failures++;
  }
  em_drop(s);
}

static void check_parse(const char *text, double want) {
  em_ref s = em_from_export_string(text, "test");
  em_ref parsed = em_float_parse(s);
  if (parsed->slots[0].f != want) {
    fprintf(stderr, "parse: %s gave %a, not %a\n", text, parsed->slots[0].f, want);
    failures++;
  }
  em_drop(parsed);
  em_drop(s);
}

int main(void) {
  static const char *const names[] = {"de_DE.UTF-8", "de_DE.utf8", "fr_FR.UTF-8", "fr_FR.utf8",
                                      "de_DE",       "fr_FR"};
  bool comma = false;
  for (size_t i = 0; i < sizeof names / sizeof names[0] && !comma; i++) {
    comma = setlocale(LC_ALL, names[i]) != NULL && strcmp(localeconv()->decimal_point, ",") == 0;
  }
  if (!comma) {
    printf("no locale with a comma\n");
    return 0;
  }
  check_text(1.5, "1.5");
  check_text(0.1, "0.1");
  check_text(-2.0, "-2.0");
  check_text(1e21, "1e+21");
  check_text(1.25e-7, "1.25e-7");
  check_text(4.0, "4.0");
  check_parse("2.5", 2.5);
  check_parse("-0.125", -0.125);
  check_parse("1.5e3", 1500.0);
  if (failures != 0) return 1;
  return em_exit(NULL);
}
"#;

#[test]
fn float_text_does_not_follow_the_locale() {
    let Some(cc) = cc() else {
        return;
    };
    let dir = out_dir("float-locale");
    std::fs::write(dir.join("main.c"), LOCALE_TEST).unwrap();
    std::fs::write(dir.join(RUNTIME_C_FILE), RUNTIME_C).unwrap();
    std::fs::write(dir.join(RUNTIME_H_FILE), RUNTIME_H).unwrap();
    std::fs::write(dir.join(EMELA_H_FILE), EMELA_H).unwrap();
    let built = Command::new(cc)
        .args([
            "-std=c11",
            "-fno-strict-aliasing",
            "-pthread",
            "-I.",
            "-O1",
            "-DEMELA_LEAK_CHECK",
            "-o",
            "main",
            "main.c",
            RUNTIME_C_FILE,
            "-lm",
        ])
        .current_dir(&dir)
        .output()
        .expect("cannot start cc");
    assert!(
        built.status.success(),
        "cc failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let mut command = Command::new(dir.join("main"));
    command.current_dir(&dir);
    let ran = run_with_timeout(command, Duration::from_secs(120)).expect("the program timed out");
    let stdout = String::from_utf8_lossy(&ran.stdout);
    let stderr = String::from_utf8_lossy(&ran.stderr);
    if stdout == NO_LOCALE {
        eprintln!("no locale with a comma as the decimal point is installed: nothing was checked");
        return;
    }
    assert_eq!((ran.status.code(), &*stdout, &*stderr), (Some(0), "", ""));
}
