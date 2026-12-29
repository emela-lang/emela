#!/bin/sh
# Compiles only the library crates of the workspace with the opt-level of the profile. The tests and
# the binaries get opt-level 0.
#
#   RUSTC_WORKSPACE_WRAPPER=scripts/ci/rustc-optimize-libraries.sh cargo nextest archive …
#
# Cargo calls it with rustc and its arguments, for the crates of the workspace and not for the
# dependencies.
#
# What the tests wait for is the compiler under test, which is in the library crates. The test
# binaries, `emela` and the cdylib of emela-playground only call it, and optimizing them took more
# CPU time than optimizing the compiler. A profile cannot tell them apart: it sets one opt-level for
# every target of a package.
set -eu

library=
previous=
for arg do
  if [ "$previous $arg" = "--crate-type lib" ]; then library=1; fi
  previous="$arg"
done

if [ -z "$library" ]; then
  for arg do
    shift
    case "$arg" in opt-level=*) arg=opt-level=0 ;; esac
    set -- "$@" "$arg"
  done
fi

exec "$@"
