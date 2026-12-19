<#
.SYNOPSIS
Merges crmne/zapfast's main into the current branch, leaving out what upstream
changed in the code this fork removed: calling code, status updates and
communities.

.DESCRIPTION
This fork places and answers no calls; it keeps only their history. It also
does not take the status updates or communities pages. A merge from upstream
would bring the removed code back or conflict over it. This script starts the
merge without committing, then:

- keeps every file of the removed code removed, whatever upstream did to it,
  and removes calling files upstream added (by name); src/camera.rs stays,
  since the composer takes photos with it;
- keeps this fork's own version of the call files it rewrote, and saves what
  upstream changed in them to .git/upstream-call-changes.diff for review,
  since a fix to call history may be in there;
- lists the conflicts left in shared files (app.rs, worker.rs and the like),
  which need a hand: keep this fork's side where it is calling, status or
  communities code.

Nothing is committed unless -Commit is given and no conflict is left.

.PARAMETER Upstream
The ref to merge. Default: origin/main (crmne/zapfast).

.PARAMETER NoFetch
Do not fetch before merging.

.PARAMETER Commit
Commit the merge when nothing is left to resolve.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File scripts\merge-upstream.ps1
#>
param(
    [string]$Upstream = 'origin/main',
    [switch]$NoFetch,
    [switch]$Commit
)

$ErrorActionPreference = 'Stop'
# The script handles git's non-zero exits itself (a conflicting merge,
# git diff --quiet, git grep finding nothing); do not let PowerShell
# turn them into terminating errors.
$PSNativeCommandUseErrorActionPreference = $false

# The calling code this fork removed, plus the status updates and
# communities pages this fork does not take. A directory covers everything
# under it. src/camera.rs stays: upstream's viewfinder takes photos with it
# from the composer, which is not calling code.
$Removed = @(
    'examples/aec_replay.rs',
    'src/call_audio.rs',
    'src/call_audio',
    'src/call_diag.rs',
    'src/call_tones.rs',
    'src/video_rate.rs',
    'src/ui/call.rs',
    'src/ui/call',
    'src/demo/tour/calls.rs',
    'src/demo/tour/feeds.rs',
    'src/ui/updates.rs',
    'src/ui/communities.rs',
    'src/backend/worker/statuses.rs'
)

# New upstream files whose names say they are calling code.
$CallingNames = '^(src/call_[^/]+|src/call_audio/.+|src/video_rate[^/]*|src/ui/call(\.rs|/.+)|src/demo/tour/(calls|feeds)[^/]*|examples/aec[^/]*)$'

# Call files this fork rewrote around call history: ours wins.
$Ours = @(
    'src/calls.rs',
    'src/app/calls.rs',
    'src/backend/worker/calls.rs',
    'src/ui/calls.rs'
)

# Names of removed code, to warn about if the merge brings them back into
# shared files: calling code, and the status and communities pages.
$Leftovers = 'call_audio|call_tones|call_diag|video_rate|ui::call::|CallUpdate|CallPhase|Action::(StartCall|StartVideoCall|AnswerCall|DeclineCall|HangupCall)|Command::(StartCall|AnswerCall|DeclineCall|HangupCall|JoinCallLink)|Event::(Call|CallVideo|CallDevices)\b|group_calls_enabled|status_viewer|status_composing|status_background|selected_community|ui::(updates|communities)|super::(updates|communities)::|mod statuses|statuses::|Page::(Updates|Communities)'

# Not named Git: PowerShell names are case-insensitive, so a Git function
# would shadow git.exe for every plain `git` call below, recurse into
# itself, and throw on the non-zero exits the script handles itself
# (a conflicting merge, git diff --quiet, git grep finding nothing).
function Invoke-Git {
    & git.exe @args
    if ($LASTEXITCODE -ne 0) { throw "git $($args -join ' ') failed ($LASTEXITCODE)" }
}

function Lines($text) {
    # The comma keeps a one-line result an array: unrolled to a string,
    # [0] would take its first character (the C of the checkout path).
    ,@($text -split "`r?`n" | Where-Object { $_ -ne '' })
}

Set-Location (Lines (& git rev-parse --show-toplevel))[0]
$gitDir = (Lines (& git rev-parse --git-dir))[0]

if (Test-Path (Join-Path $gitDir 'MERGE_HEAD')) {
    Write-Host 'A merge is already in progress. Finish it, or run: git merge --abort'
    exit 1
}
if ((Lines (& git status --porcelain)).Count -gt 0) {
    Write-Host 'The working tree has uncommitted changes. Commit or stash them first.'
    exit 1
}

if (-not $NoFetch) {
    $remote = $Upstream.Split('/')[0]
    Write-Host "Fetching $remote..."
    Invoke-Git fetch $remote
}

$base = (Lines (& git merge-base HEAD $Upstream))[0]
if (-not $base) { throw "No common ancestor with $Upstream." }
$incoming = (Lines (& git rev-list --count "HEAD..$Upstream"))[0]
if ($incoming -eq '0') {
    Write-Host "Already up to date with $Upstream."
    exit 0
}
Write-Host "Merging $incoming commit(s) from $Upstream..."

& git merge --no-ff --no-commit $Upstream | Out-Host
# A non-zero exit here means conflicts, which are handled below.

# 1. The removed calling code stays removed.
$dropped = @()
foreach ($path in $Removed) {
    $present = Lines (& git ls-files -- $path)
    if ($present.Count -gt 0 -or (Test-Path $path)) {
        & git rm -r -q -f --ignore-unmatch -- $path | Out-Null
        if (Test-Path $path) { Remove-Item -Recurse -Force $path }
        $dropped += $path
    }
}
$added = Lines (& git diff --name-only --diff-filter=A $base $Upstream)
foreach ($path in $added) {
    if ($path -match $CallingNames -and ($dropped -notcontains $path)) {
        & git rm -r -q -f --ignore-unmatch -- $path | Out-Null
        if (Test-Path $path) { Remove-Item -Recurse -Force $path }
        $dropped += $path
    }
}

# 2. Our rewritten call files win; upstream's changes to them are saved.
$kept = @()
$review = Join-Path $gitDir 'upstream-call-changes.diff'
foreach ($path in $Ours) {
    & git diff --quiet $base $Upstream -- $path
    if ($LASTEXITCODE -ne 0) {
        Invoke-Git checkout HEAD -- $path
        $kept += $path
    }
}
if ($kept.Count -gt 0) {
    & git diff $base $Upstream -- $kept | Out-File -Encoding utf8 $review
}

# 3. What is left.
$conflicts = Lines (& git diff --name-only --diff-filter=U)
$staged = Lines (& git diff --cached --name-only)
$stray = @()
if ($staged.Count -gt 0) {
    $stray = Lines (& git grep --cached -n -E $Leftovers -- $staged)
}

Write-Host ''
if ($dropped.Count -gt 0) {
    Write-Host 'Kept removed (calling code):'
    $dropped | ForEach-Object { Write-Host "  $_" }
}
if ($kept.Count -gt 0) {
    Write-Host "Kept this fork's version (upstream's changes saved to $review):"
    $kept | ForEach-Object { Write-Host "  $_" }
    Write-Host '  Read that file: a fix to call history may need carrying over by hand.'
}
if ($stray.Count -gt 0) {
    Write-Host ''
    Write-Host 'Removed calling code the merge brought back into shared files (check these):'
    $stray | Select-Object -First 40 | ForEach-Object { Write-Host "  $_" }
    if ($stray.Count -gt 40) { Write-Host "  ... and $($stray.Count - 40) more" }
}
if ($conflicts.Count -gt 0) {
    Write-Host ''
    Write-Host 'Conflicts left to resolve by hand (keep this fork''s side for calling code):'
    $conflicts | ForEach-Object { Write-Host "  $_" }
    Write-Host ''
    Write-Host 'Resolve them, git add the files, then git commit. To give up: git merge --abort'
    exit 1
}

if ($Commit) {
    Invoke-Git commit --no-edit
    Write-Host 'Merged and committed. Build and run the checks before pushing.'
} else {
    Write-Host ''
    Write-Host 'No conflicts left. Review with: git diff --cached'
    Write-Host 'Then: git commit --no-edit   (or git merge --abort)'
}
