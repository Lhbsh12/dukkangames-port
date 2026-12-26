#requires -Version 7.4
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
throw 'Legacy RSA-SHA256 signing script (scripts/sign-release.ps1) is retired. Use scripts/sign-ed25519.mjs (Ed25519 is the active release signing scheme).'
