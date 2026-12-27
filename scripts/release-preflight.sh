#!/usr/bin/env bash
# Validate the credentials required before a release tag can build.
# This script never prints secret values and does not publish anything.
set -euo pipefail

cd "$(dirname "$0")/.."

is_release_tag() {
  if [[ "${LUMORA_RELEASE_TAG:-0}" == "1" ||
    "${GITHUB_REF_TYPE:-}" == "tag" ||
    "${GITHUB_REF:-}" == refs/tags/* ]]; then
    return 0
  fi
  if [[ -n "${GITHUB_REF:-}" || -n "${GITHUB_REF_TYPE:-}" ]]; then
    return 1
  fi
  git describe --exact-match --tags HEAD >/dev/null 2>&1
}

if ! is_release_tag; then
  exit 0
fi

release_error() {
  local english="$1" simplified="$2" traditional="$3"
  printf 'error: %s\n错误：%s\n錯誤：%s\n' "$english" "$simplified" "$traditional" >&2
  exit 1
}

present() { [[ -n "${!1:-}" ]]; }

missing_signing=()
for variable in MACOS_CERT_P12 MACOS_CERT_PASSWORD APPLE_TEAM_ID; do
  present "$variable" || missing_signing+=("$variable")
done
if (( ${#missing_signing[@]} > 0 )); then
  missing_list="$(IFS=', '; echo "${missing_signing[*]}")"
  release_error \
    "Release tags require complete Developer ID signing credentials. Missing: $missing_list." \
    "发布标签必须提供完整的 Developer ID 签名凭据。缺少：$missing_list。" \
    "發佈標籤必須提供完整的 Developer ID 簽名憑據。缺少：$missing_list。"
fi

[[ "$APPLE_TEAM_ID" =~ ^[A-Z0-9]{10}$ ]] || release_error \
  "APPLE_TEAM_ID must be the 10-character team ID for a release tag." \
  "发布标签的 APPLE_TEAM_ID 必须是 10 位字母数字团队 ID。" \
  "發佈標籤的 APPLE_TEAM_ID 必須是 10 位英數團隊 ID。"

if present NOTARY_KEY_ID && present NOTARY_ISSUER_ID && present NOTARY_KEY_P8; then
  notary_mode_en="App Store Connect API key"
  notary_mode_zh="App Store Connect API 密钥"
  notary_mode_tw="App Store Connect API 金鑰"
elif present APPLE_ID && present APPLE_APP_PASSWORD; then
  notary_mode_en="Apple ID app-specific password"
  notary_mode_zh="Apple ID 专用密码"
  notary_mode_tw="Apple ID 專用密碼"
else
  release_error \
    "Release tags require complete notarization credentials: NOTARY_KEY_ID + NOTARY_ISSUER_ID + NOTARY_KEY_P8, or APPLE_ID + APPLE_APP_PASSWORD." \
    "发布标签必须提供完整的公证凭据：NOTARY_KEY_ID + NOTARY_ISSUER_ID + NOTARY_KEY_P8，或 APPLE_ID + APPLE_APP_PASSWORD。" \
    "發佈標籤必須提供完整的公證憑據：NOTARY_KEY_ID + NOTARY_ISSUER_ID + NOTARY_KEY_P8，或 APPLE_ID + APPLE_APP_PASSWORD。"
fi

printf '%s\n' \
  "Release signing preflight passed ($notary_mode_en)." \
  "发布签名预检通过（$notary_mode_zh）。" \
  "發佈簽名預檢通過（$notary_mode_tw）。"
