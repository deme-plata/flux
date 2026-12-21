#!/bin/bash
# truth-test.sh <fluxc to judge> [label]
# One small project. Change ONE thing at a time, in twelve different ways. After every change the finished program must say
# what the files say: once with the build folder kept, once with it deleted. Then undo the change and look again.
# A build tool that hands back something old fails here. Runs in its own folder with its own home; needs no internet.
# TC = the folder with cargo and rustc (default: the ones on your PATH). TRUTH_DIR = where to work (default: the temp folder).
set -uo pipefail
F=$(readlink -f "$1"); TC=${TC:-$(dirname "$(command -v cargo)")}; RH=${RUSTUP_HOME:-$HOME/.rustup}
BASE=${TRUTH_DIR:-${TMPDIR:-/tmp}}; D=$(mktemp -d "$BASE/truth-XXXX"); P=$D/p; mkdir -p $D/home $P/src $P/words/src $P/outside $P/cside
trap 'rm -rf "$D"' EXIT
cd $P
cat > Cargo.toml <<'E'
[package]
name = "truth"
version = "0.1.0"
edition = "2021"
[features]
loud = []
[dependencies]
words = { path = "words" }
[workspace]
E
cat > words/Cargo.toml <<'E'
[package]
name = "words"
version = "0.1.0"
edition = "2021"
build = "build.rs"
E
cat > words/build.rs <<'E'
// makes a piece of Rust from a text file, and a small C library: two things a library can carry that are not its own source
use std::{env, fs, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=recipe.txt"); println!("cargo:rerun-if-changed=../cside/c.c");
    let out = env::var("OUT_DIR").unwrap();
    fs::write(format!("{out}/made.rs"), format!("pub const MADE: &str = {:?};", fs::read_to_string("recipe.txt").unwrap().trim())).unwrap();
    assert!(Command::new("cc").args(["-O1", "-c", "../cside/c.c", "-o"]).arg(format!("{out}/c.o")).status().unwrap().success());
    let _ = fs::remove_file(format!("{out}/libcside.a"));
    assert!(Command::new("ar").arg("crsD").arg(format!("{out}/libcside.a")).arg(format!("{out}/c.o")).status().unwrap().success());
    println!("cargo:rustc-link-search=native={out}"); println!("cargo:rustc-link-lib=static=cside");
}
E
cat > words/src/lib.rs <<'E'
mod near;
#[path = "../../outside/far.rs"] mod far;
include!(concat!(env!("OUT_DIR"), "/made.rs"));
extern "C" { fn c_number() -> i32; }
pub fn say() -> String {
    format!("own={} text={} bytes={} near={} far={} made={} env={} c={}", "OWN0", include_str!("../greeting.txt").trim(),
        String::from_utf8_lossy(include_bytes!("../picture.bin")).trim(), near::NEAR, far::FAR, MADE, option_env!("TRUTH_WORD").unwrap_or("none"), unsafe { c_number() })
}
E
cat > src/main.rs <<'E'
fn main() {
    println!("{} main={} page={} feature={} version={}", words::say(), "MAIN0", include_str!("../page.txt").trim(), cfg!(feature = "loud"), env!("CARGO_PKG_VERSION"));
}
E
declare -A V=([own]=OWN0 [text]=TEXT0 [bytes]=BYTES0 [near]=NEAR0 [far]=FAR0 [made]=MADE0 [env]=ENV0 [c]=100 [main]=MAIN0 [page]=PAGE0 [feature]=false [version]=0.1.0)
write() { # puts the wanted values into the files; only a file whose content differs is touched
  put() { [ "$(cat "$1" 2>/dev/null)" = "$2" ] || { sleep 0.02; printf '%s\n' "$2" > "$1"; }; }
  put words/greeting.txt "${V[text]}"; put words/picture.bin "${V[bytes]}"; put words/recipe.txt "${V[made]}"; put page.txt "${V[page]}"
  put words/src/near.rs "pub const NEAR: &str = \"${V[near]}\";"; put outside/far.rs "pub const FAR: &str = \"${V[far]}\";"; put cside/c.c "int c_number(void) { return ${V[c]}; }"
  grep -q "\"${V[own]}\"" words/src/lib.rs || sed -i -E "s/\"OWN[0-9]\"/\"${V[own]}\"/" words/src/lib.rs
  grep -q "\"${V[main]}\"" src/main.rs || sed -i -E "s/\"MAIN[0-9]\"/\"${V[main]}\"/" src/main.rs
  grep -q "^version = \"${V[version]}\"" Cargo.toml || sed -i -E "s/^version = .*/version = \"${V[version]}\"/" Cargo.toml; }
want() { echo "own=${V[own]} text=${V[text]} bytes=${V[bytes]} near=${V[near]} far=${V[far]} made=${V[made]} env=${V[env]} c=${V[c]} main=${V[main]} page=${V[page]} feature=${V[feature]} version=${V[version]}"; }
pass=0; fail=0; t0=$(date +%s.%N)
look() { # look <what we did>
  write; local f=(); [ "${V[feature]}" = true ] && f=(--features loud)
  if ! env -i HOME=$D/home RUSTUP_HOME="$RH" PATH=$TC:/usr/bin:/bin CARGO_HOME=$D/home/.cargo CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=4 TRUTH_WORD="${V[env]}" FLUX_STORY=0 FLUX_GUARD_MEM_GB=${FLUX_GUARD_MEM_GB:-3} \
      FLUX_AUTOUPDATE=0 FLUX_PULSE_QUIET=1 "$F" build --release "${f[@]}" > $D/build.log 2>&1; then fail=$((fail+1)); echo "FAIL  $1: the build itself failed"; tail -5 $D/build.log; return; fi
  local got; got=$(target/release/truth 2>&1)
  if [ "$got" = "$(want)" ]; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL  $1"; echo "      program says: $got"; echo "      files say:    $(want)"; fi; }
echo "judging $("$F" version | head -1)"
look "first build"; rm -rf target; look "folder deleted, nothing changed"
change() { # change <name> <new value> <plain words>
  local old=${V[$1]}
  V[$1]=$2; look "$3, folder kept"; rm -rf target; look "$3, folder deleted"
  V[$1]=$old; look "$3, change undone"; rm -rf target; look "$3, change undone and folder deleted"
  # and the case that hurts most: change it while no build folder exists at all
  rm -rf target; V[$1]=$2; look "$3, changed while the folder was gone"; V[$1]=$old; rm -rf target; look "$3, back again while the folder was gone"; }
change text    TEXT1  "a text inside a library"
change bytes   BYTES1 "a picture inside a library"
change far     FAR1   "a module from another folder"
change made    MADE1  "generated code"
change env     ENV1   "a word from the environment"
change c       200    "a small C library"
change near    NEAR1  "a module beside the library"
change own     OWN1   "the library's own source"
change main    MAIN1  "the program's own source"
change page    PAGE1  "a text inside the program itself"
change feature true   "a feature switched on"
change version 0.1.1  "the version number"
echo "truth test: $pass right, $fail wrong, $(echo "$(date +%s.%N) $t0" | awk '{printf "%.0f", $1-$2}') s"
[ $fail = 0 ]
