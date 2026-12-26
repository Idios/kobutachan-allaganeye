#!/usr/bin/env bash
# format-cleanup-log.sh — Pretty-print cleanup NDJSON events from stdin or file.
#
# Usage:
#   scripts/cleanup-claude-branches.sh --apply | scripts/format-cleanup-log.sh
#   scripts/format-cleanup-log.sh < cleanup.ndjson
#
# Requires: jq (preferred) or node (fallback).
# Without either, falls back to plain echo of stdin.
#
# Output format (one line per NDJSON event):
#   [cleanup-claude-branches] deleted feat-old
#   [cleanup-claude-branches] kept feat-wip (reason: not-merged)
#   [cleanup-claude-branches] summary: 1 deleted / 1 kept / 2 total

set -u

_NODE_FORMATTER='
const fs = require("node:fs");
const files = process.argv.slice(1);
const text = files.length > 0
  ? files.map((f) => fs.readFileSync(f, "utf8")).join("\n")
  : fs.readFileSync(0, "utf8");
for (const raw of text.split(/\r?\n/)) {
  const line = raw.trim();
  if (!line) continue;
  let obj;
  try { obj = JSON.parse(line); } catch { continue; }
  if (!obj || typeof obj !== "object" || Array.isArray(obj)) continue;
  const script = obj.script ?? "?";
  const event = obj.event ?? "?";
  const name = obj.name;
  const reason = obj.reason;
  if (event === "start") {
    console.log(`[${script}] start (apply=${Boolean(obj.apply)})`);
  } else if (event === "summary") {
    const kept = obj.kept ?? 0;
    const total = obj.total ?? 0;
    if (obj.deleted !== undefined && obj.deleted !== null) {
      console.log(`[${script}] summary: ${obj.deleted} deleted / ${kept} kept / ${total} total`);
    } else {
      console.log(`[${script}] summary: ${obj.removed ?? 0} removed / ${kept} kept / ${total} total`);
    }
  } else if (event === "error") {
    console.log(`[${script}] error: ${obj.message ?? "?"}`);
  } else if (reason) {
    console.log(`[${script}] ${event} ${name} (reason: ${reason})`);
  } else if (name) {
    console.log(`[${script}] ${event} ${name}`);
  } else {
    console.log(`[${script}] ${event}`);
  }
}
'

if command -v jq >/dev/null 2>&1; then
  jq -R -r '
    fromjson? | select(type == "object") |
    if .event == "start" then
      "[\(.script // "?")] start (apply=\(.apply // false))"
    elif .event == "summary" then
      if .deleted != null then
        "[\(.script // "?")] summary: \(.deleted) deleted / \(.kept // 0) kept / \(.total // 0) total"
      else
        "[\(.script // "?")] summary: \(.removed // 0) removed / \(.kept // 0) kept / \(.total // 0) total"
      end
    elif .event == "error" then
      "[\(.script // "?")] error: \(.message // "?")"
    elif .reason then
      "[\(.script // "?")] \(.event // "?") \(.name) (reason: \(.reason))"
    elif .name then
      "[\(.script // "?")] \(.event // "?") \(.name)"
    else
      "[\(.script // "?")] \(.event // "?")"
    end
  ' "$@"
elif command -v node >/dev/null 2>&1; then
  node -e "${_NODE_FORMATTER}" -- "$@"
else
  # No jq and no node: pass NDJSON through as-is
  cat "$@"
fi
