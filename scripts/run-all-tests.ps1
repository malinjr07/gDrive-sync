# Runs every automated check and writes reports to .\test-reports (Windows PowerShell 5+ / pwsh).
# Usage: powershell -ExecutionPolicy Bypass -File scripts\run-all-tests.ps1 [-Quick]
param([switch]$Quick)
$ErrorActionPreference = "Continue"
Set-Location (Join-Path $PSScriptRoot "..")
$Out = "test-reports"
if (Test-Path $Out) { Remove-Item -Recurse -Force $Out }
New-Item -ItemType Directory $Out | Out-Null
$Summary = Join-Path $Out "summary.md"

@(
  "# Test report", "",
  "- Date: $(Get-Date -Format o)",
  "- OS: $([System.Environment]::OSVersion.VersionString)",
  "- rustc: $(rustc --version 2>&1)",
  "- cargo: $(cargo --version 2>&1)",
  "- node: $(node --version 2>&1)", "",
  "| Step | Check | Result | Log |",
  "|---|---|---|---|"
) | Set-Content -Encoding utf8 $Summary

function Step($Id, $Name, $Log, [string[]]$Cmd) {
  Write-Host "==> [$Id] $Name"
  $logPath = Join-Path $Out $Log
  & $Cmd[0] $Cmd[1..($Cmd.Length - 1)] *> $logPath
  $code = $LASTEXITCODE
  $result = if ($code -eq 0) { "PASS" } else { "FAIL (exit $code)" }
  Add-Content -Encoding utf8 $Summary "| $Id | $Name | $result | $Log |"
  Write-Host "    $result"
}

function Has($sub) { cargo $sub --version *> $null; return ($LASTEXITCODE -eq 0) }

Step "BUILD" "build UI (needed by the Tauri crate)" "00-ui-build.txt" @("npm.cmd", "run", "build")
Step "QA-001" "rustfmt" "01-fmt.txt" @("cargo", "fmt", "--all", "--check")
Step "QA-002" "clippy (deny warnings)" "02-clippy.txt" @("cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings")
if (Has "nextest") {
  Step "TEST" "Rust tests (nextest)" "03-rust-tests.txt" @("cargo", "nextest", "run", "--workspace", "--locked", "--profile", "ci")
  Copy-Item "target\nextest\ci\junit.xml" (Join-Path $Out "rust-junit.xml") -ErrorAction SilentlyContinue
} else {
  Step "TEST" "Rust tests (cargo test)" "03-rust-tests.txt" @("cargo", "test", "--workspace", "--locked", "--no-fail-fast")
}
Step "SEC-001" "keychain test (ignored tests)" "04-rust-ignored.txt" @("cargo", "test", "-p", "gds-drive", "--locked", "--", "--ignored")
if (Has "audit") { Step "SEC-016" "cargo audit" "05-cargo-audit.txt" @("cargo", "audit") } else { Add-Content $Summary "| SEC-016 | cargo audit | SKIPPED (install cargo-audit) | - |" }
if (Has "deny") { Step "SEC-017" "cargo deny" "06-cargo-deny.txt" @("cargo", "deny", "check") } else { Add-Content $Summary "| SEC-017 | cargo deny | SKIPPED (install cargo-deny) | - |" }
if (-not $Quick) {
  if (Has "llvm-cov") {
    Step "QA-004" "coverage (core + drive)" "07-coverage.txt" @("cargo", "llvm-cov", "--locked", "-p", "gds-core", "-p", "gds-drive", "--summary-only", "--fail-under-lines", "80")
  } else { Add-Content $Summary "| QA-004 | coverage | SKIPPED (install cargo-llvm-cov) | - |" }
  Step "QA-002b" "clippy pedantic (advisory)" "11-clippy-pedantic.txt" @("cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-W", "clippy::pedantic")
}
Step "UI" "JavaScript tests" "08-js-tests.txt" @("npm.cmd", "run", "test:report")
Step "QA-003" "eslint" "09-eslint.txt" @("npm.cmd", "run", "lint")
Step "SEC-016b" "npm audit (high+)" "10-npm-audit.txt" @("npm.cmd", "audit", "--audit-level=high")
if (Get-Command gitleaks -ErrorAction SilentlyContinue) {
  Step "SEC-023" "gitleaks" "12-gitleaks.txt" @("gitleaks", "detect", "--no-banner", "--source", ".")
} else { Add-Content $Summary "| SEC-023 | gitleaks | SKIPPED (optional) | - |" }

Write-Host ""
Write-Host "Done. Summary: $Summary"
Get-Content $Summary
