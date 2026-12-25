#!/usr/bin/env bash
# Before a push: the tests, the end-to-end ones (real repositories, real
# terminals, a real daemon; under two minutes together), and the Windows side.
# Edit prediction's runs a real model only when IDEAE_PREDICT_SERVER and
# IDEAE_PREDICT_MODEL name one.
set -euo pipefail
cd "$(dirname "$0")/.."

# The browser's two tests need a Chrome, and pass without running where
# there is none: said here, where a passing test's own words are not shown.
chrome="${IDEAE_CHROME:-}"
for app in "Google Chrome" Chromium "Microsoft Edge" "Brave Browser"; do
  [ -d "/Applications/$app.app" ] && chrome=$app
done
for program in google-chrome google-chrome-stable chromium chromium-browser brave-browser brave; do
  command -v "$program" >/dev/null 2>&1 && chrome=$program
done
[ -n "$chrome" ] || echo "no Chrome or Chromium here: the browser's tests are skipped (name one in IDEAE_CHROME)" >&2

# What cargo built before and leaves (docs/building.md): a check is run often enough.
scripts/sweep-target.py || true

cargo build
scripts/string-slices.sh
scripts/ui-scale-traits.py
cargo test
# Each run's count of tests passed is the count it began with: a run that
# ends early with success (a test's process gone) is no pass.
ran=$(mktemp)
trap 'rm -f "$ran"' EXIT
cargo test -- --ignored \
  an_acp_agent \
  a_sql_file_runs \
  task::databases_tests \
  an_open_file \
  two_variants \
  two_agents \
  an_opencode_2_task \
  a_question_beside \
  agents_start_agents \
  agents_work_across_projects \
  agents_start_subagents \
  a_ticket_task_is_named \
  a_task_being_made \
  the_tasks_of_the_last_run \
  a_window_that_does_not_read \
  a_window_that_quits_leaves \
  two_windows_share_the_store \
  a_remote_daemon \
  a_remote_project \
  a_task_is_set_up_checked_and_torn_down \
  a_new_task_s_build_is_cloned \
  an_archived_task \
  a_page_tells_the_tab \
  a_task_s_browser_wakes_when_called \
  a_user_browser_has_no_port \
  a_new_task_is_signed_in_to_its_stands_only \
  a_page_opened_by_a_user_tab_goes_to_its_task \
  devtools_without_a_port \
  a_stream_has_the_screen_s_pixels \
  a_local_model_predicts_at_the_cursor \
  a_local_model_predicts_the_next_edits \
  two_tasks_share_one_rust_analyzer \
  a_review_s_language_servers_start_before_a_file \
  an_agent_asks_the_language_server 2>&1 | tee "$ran"
awk '/^running [0-9]+ tests?$/ { if (want != "") bad = 1; want = $2 }
     /^test result: ok\. [0-9]+ passed/ { if ($4 != want) bad = 1; want = "" }
     END { if (want != "" || bad) { print "an end-to-end run ended before its tests did" > "/dev/stderr"; exit 1 } }' "$ran"

if rustup target list --installed 2>/dev/null | grep -q x86_64-pc-windows-gnu; then
  # With the tests: CI builds them there too, and code only they have was once left for Unix alone.
  cargo check --tests --target x86_64-pc-windows-gnu --target-dir target/win
else
  echo "no x86_64-pc-windows-gnu target: the Windows side is not checked" >&2
fi
