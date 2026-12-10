#!/bin/sh
# Tests for the release pipeline (.github/workflows/release.yml) and the unsigned Mac
# build it uses (scripts/release-mac.sh --unsigned).
#   scripts/test-release-workflow.sh
# Needs ruby (its YAML parser); runs actionlint too when it is installed.
# What it checks, without building or running anything on GitHub:
#  - the workflow runs only on v* tags or by hand (never on a branch push or a pull request),
#    and only a v* tag publishes;
#  - the UI tests run on macOS, Windows and Linux, and build needs them, publish needs build,
#    and nothing skips the gate (no if: always()/failure() on build or publish, no
#    continue-on-error on the tests);
#  - only publish can write to the repo, and it uses softprops/action-gh-release;
#  - the only secret is the optional updater key, and never on the Mac build;
#  - the in-app updater reads the stable releases/latest URL first;
#  - release-mac.sh accepts --unsigned and refuses an unknown flag.
set -eu
cd "$(dirname "$0")/.."
wf=.github/workflows/release.yml
pass=0 fail=0
ok() { pass=$((pass + 1)); echo "ok   $1"; }
no() { fail=$((fail + 1)); echo "FAIL $1" >&2; }
check() { name="$1"; shift; if "$@" >/dev/null 2>&1; then ok "$name"; else no "$name"; fi; }

command -v ruby >/dev/null || { echo "skipped: no ruby" >&2; exit 77; }
# One Ruby expression over the parsed workflow: `q 'expr'` is true or false.
q() { ruby -ryaml -e 'w = YAML.safe_load(File.read(ARGV[0]), aliases: true); exit(eval(ARGV[1]) ? 0 : 1)' "$wf" "$1"; }

check "the workflow parses as YAML" q 'w.is_a?(Hash)'
# (YAML 1.1 reads the key `on` as true.)
check "triggers: a tag push or by hand" q 'w[true].keys.sort == ["push", "workflow_dispatch"]'
check "tag pattern is v*" q 'w[true]["push"].keys == ["tags"] && w[true]["push"]["tags"] == ["v*"]'
check "no branch push or pull request trigger" q '!w[true]["push"].key?("branches") && !w[true].key?("pull_request")'
check "jobs are ui-tests, build, publish" q 'w["jobs"].keys.sort == %w[build publish ui-tests]'
check "UI tests on macOS, Windows and Linux" q 'w["jobs"]["ui-tests"]["strategy"]["matrix"]["os"].sort == %w[macos-latest ubuntu-latest windows-latest]'
check "UI tests run scripts/test-all.sh" q 'w["jobs"]["ui-tests"]["steps"].any? { |s| s["run"].to_s.include?("scripts/test-all.sh") }'
check "no test step may fail quietly" q 'w["jobs"]["ui-tests"]["steps"].none? { |s| s["continue-on-error"] } && !w["jobs"]["ui-tests"]["continue-on-error"]'
check "build needs ui-tests" q 'Array(w["jobs"]["build"]["needs"]) == ["ui-tests"]'
check "build on macOS, Windows and Linux" q 'w["jobs"]["build"]["strategy"]["matrix"]["include"].map { |m| m["os"] }.sort == %w[macos-latest ubuntu-latest windows-latest]'
check "publish needs build" q 'Array(w["jobs"]["publish"]["needs"]) == ["build"]'
check "only a v* tag publishes" q 'w["jobs"]["publish"]["if"] == "startsWith(github.ref, '"'refs/tags/v'"')"'
check "the release is a draft until every file is attached" q 's = w["jobs"]["publish"]["steps"]; i = s.index { |x| x["uses"].to_s.start_with?("softprops/") }; s[i]["with"]["draft"] == true && s[(i + 1)..].any? { |x| x["run"].to_s.include?("--draft=false") }'
check "downloads.json and the update feed point at releases/latest" sh -c "grep -q 'releases/latest/download' $wf && grep -q 'latest-\$os.json' $wf"
check "build and publish never bypass the gate" q '%w[build publish].none? { |j| w["jobs"][j]["if"].to_s =~ /always|failure|cancelled/ || w["jobs"][j]["continue-on-error"] }'
check "only publish can write" q 'w["permissions"] == {"contents" => "read"} && w["jobs"].all? { |n, j| n == "publish" ? j["permissions"] == {"contents" => "write"} : j["permissions"].nil? }'
check "publish uses softprops/action-gh-release" q 'w["jobs"]["publish"]["steps"].any? { |s| s["uses"].to_s.start_with?("softprops/action-gh-release@") }'
check "every platform's installer is attached" q 'f = w["jobs"]["build"]["strategy"]["matrix"]["include"].map { |m| m["files"] }.join; %w[.dmg -setup.exe .deb .AppImage].all? { |e| f.include?(e) }'
check "the Mac build is release-mac.sh --unsigned" q 'w["jobs"]["build"]["steps"].any? { |s| s["run"].to_s.strip == "sh scripts/release-mac.sh --unsigned" }'
check "the Linux build is release-linux.sh" q 'w["jobs"]["build"]["steps"].any? { |s| s["run"].to_s.strip == "sh scripts/release-linux.sh" }'
check "no secret but the updater key" sh -c "! grep -o 'secrets\.[A-Za-z_]*' $wf | grep -qv 'secrets\.TAURI_SIGNING_PRIVATE_KEY\(_PASSWORD\)\?\$'"
check "no Apple credentials" sh -c "! grep -n 'APPLE_' $wf"
check "the Mac build never gets the updater key" q 'w["jobs"]["build"]["steps"].select { |s| s["run"].to_s.include?("release-mac.sh") }.all? { |s| s["env"].nil? }'
check "no Mac update feed from CI" sh -c "! grep -v '^ *#' $wf | grep -q 'latest-darwin\\|--arm\\|--intel'"
check "the updater reads releases/latest first" ruby -rjson -e 'e = JSON.parse(File.read("apps/desktop/src-tauri/tauri.conf.json"))["plugins"]["updater"]["endpoints"]; exit(e.first == "https://github.com/ashishc/commonshell/releases/latest/download/latest-{{target}}.json" && e.include?("https://dl.commonshell.com/updates/latest.json") ? 0 : 1)'
check "update-manifest.mjs takes --linux" grep -q 'linux-x86_64' scripts/update-manifest.mjs

# release-mac.sh: the flags (only argument parsing; the build itself runs on macOS in CI).
check "release-mac.sh is valid sh" sh -n scripts/release-mac.sh
out=$(sh scripts/release-mac.sh --bogus 2>&1 || echo "rc=$?")
case "$out" in *usage:*rc=2) ok "release-mac.sh refuses an unknown flag" ;; *) no "release-mac.sh refuses an unknown flag: $out" ;; esac
check "release-mac.sh --unsigned skips signing and the updater" \
  sh -c "grep -q -- '--unsigned) UNSIGNED=yes' scripts/release-mac.sh && grep -q 'unset TAURI_SIGNING_PRIVATE_KEY' scripts/release-mac.sh"

if command -v actionlint >/dev/null; then
  check "actionlint" actionlint "$wf"
else
  echo "skip actionlint (not installed)"
fi

echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
