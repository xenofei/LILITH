# Merge guard: owner's guide

This guide is for the repository owner. It explains what the merge guard does, how to set it up once, how to use it day to day, and what to do when it refuses something or when CI opens a revert PR. It is written for someone who knows GitHub's settings pages but doesn't want to read the code.

- The public repository is `<owner>/LILITH`. `<owner>` is the `owner` in `dev/merge-guard.toml`.
- The earlier private repository is renamed to an archive and stays private. Nothing in this guide touches it after the rename.
- The design is in the spec: rules QA-019, QA-020, QA-033 to QA-036, QA-079, QA-086 and QA-087 in `docs/superpowers/specs/2026-10-12-lilith-design.md`. The settings the tools read are in `dev/merge-guard.toml`, and the protected path patterns are in `dev/protected-paths.txt`.

Commands below are for PowerShell or Windows Terminal. `lil` means the command line built from this repository, run as `cargo run -q -p lil-cli -- dev <subcommand>` from the checkout where it is built. A `lil` built in one checkout refuses to work in another, on purpose.

Contents:

1. [What the guard does and why](#1-what-the-guard-does-and-why)
2. [One-time setup](#2-one-time-setup)
3. [Everyday use](#3-everyday-use)
4. [When CI opens a revert PR and an issue](#4-when-ci-opens-a-revert-pr-and-an-issue)
5. [Rotating the agent token](#5-rotating-the-agent-token)
6. [Maintaining the privacy denylist](#6-maintaining-the-privacy-denylist)
7. [First run](#7-first-run)

---

## 1. What the guard does and why

Agents write most of the code here. The guard makes sure two things stay true however an agent behaves:

- A change to a **protected file** reaches `main` only after the reviewer App has approved that exact commit, and the App can approve only when you type its passphrase at a terminal.
- Every merge goes through `lil dev merge <PR>`, which checks everything first. You run it, never an agent (owner decision; standing rule since the rename, recorded 2026-10-21).
- Every merge into `main` carries the reviewer App's approval of the PR's exact head commit, protected files or not, and only your Windows Hello or passphrase can post it. `lil dev merge` and `lil dev merge-flow` post it after you authenticate. GitHub refuses a merge into `main` without it when the merge is made with the agent token or any other account without admin rights, because `protected-test-check` fails on a PR whose head the App hasn't approved (owner decision 2026-10-26). Your own admin login can still change the ruleset or bypass it; agents never use it (section 2.7). This needs the two ruleset settings in section 2.4.1.

Protected files are the ones that decide whether the tests and the guard itself can be trusted: spec tests, golden files, recorded fixtures, committed property-test seeds, `test-params.toml`, the hook scripts, the sources of `lil dev merge` and the guard, the settings in `dev/`, every workflow under `.github/workflows/`, `.claude/**`, `.cargo/**`, and a few build files (QA-019). The authoritative list is `dev/protected-paths.txt`. Only **adding** a file under the test homes (`crates/lil-spec-tests/**` and `**/proptest-regressions/**`) is free. Modifying or deleting any protected file, or adding one anywhere else, needs approval (QA-020).

No single mechanism is trusted on its own. A local check can be skipped, so each one has a second layer behind it.

### The layers

| Layer | What it does |
| --- | --- |
| **Git hooks** (`tools/git-hooks`) | `pre-push` refuses any push that changes `main` and runs the privacy scan on every pushed branch and tag. `pre-merge-commit` refuses a local merge into `main`. Installed by `lil dev install-hooks`. |
| **Credential helper** | `lil dev install-hooks` also makes git in that clone use only the agent token (`lil dev git-credential`), not any personal login. |
| **`lil dev merge <PR>`** | Waits for CI with nothing unlocked, then asks for your authentication, posts the reviewer App's approval of the PR's head commit, waits for CI, then merges through GitHub's merge API, pinned to that exact commit. Refuses unless CI is green, the App approved that commit, and the hooks and credential helper are installed. |
| **Ruleset on `main`** (GitHub) | Requires a pull request and the four checks below, blocks force-push and deletion, no bypass. This is the server-side backstop. |
| **CI checks** | See the next table. |
| **Post-merge check** (`post-merge.yml`) | Runs after every push to `main`. If a commit got in without a merged PR, or a protected change got in without the App's approval, or the tests fail, it opens a **revert PR** and an **issue** assigned to the owner (section 4). |
| **Agent token** (QA-087) | A fine-grained token limited to this repository, with no Administration and no Workflows permission and an expiry. It is the only credential on the machine agents run on. |
| **Read-only default token** (QA-079) | Workflows get a read-only token. Only the `post-merge-check` job can write, so it can open the revert PR and issue. |

### The four required checks

| Check | Workflow | What it covers |
| --- | --- | --- |
| `every-push` | `ci-push.yml` | Runs on every push to a branch other than `main`: rustfmt, clippy, cargo-deny, the workspace tests, the spec tests and the spec traceability report. |
| `pr-ready` | `ci-pr-ready.yml` | Runs on every pull request: everything `every-push` runs, plus cargo-audit, a release build and the Qt build and tests. The work runs in two parallel jobs, `pr-ready-rust` and `pr-ready-qt`; the `pr-ready` job always runs and passes only when both succeeded, so a failed, cancelled or skipped half fails it. On a **draft** PR it fails on purpose (a skipped required check would count as passing). Marking the PR ready for review runs it again. |
| `protected-test-check` | `ci-guard.yml` | Judges the PR's head commit with `lil` built from `main` (the PR's own code is never run). Fails unless the reviewer App approved that exact commit, on every PR, protected files or not (owner decision 2026-10-26). So it is red on every PR until you merge it with `lil dev merge`, which posts the approval and re-runs it. Runs when a PR is opened, pushed to or reopened (not on reviews, not on draft-to-ready), and never cancels a run for the same commit. Every run is its own check suite, so a commit can have more than one (after a close and reopen) and the merge needs all of them green; `lil dev approve` re-runs the red ones after posting the approval. |
| `privacy-check` | `ci-push.yml` | Runs `lil dev privacy-scan` on every commit of the pushed branch that `main` lacks. It fails if the `LIL_PRIVACY_DENYLIST` secret is missing or empty. |

A second privacy job, `privacy-check-pr`, runs on pull requests and shows the same verdict there. It is not a required check, because a required check name must come from exactly one job. `nightly.yml` (release build and coverage) is not required either.

### The privacy scan (QA-086)

The repository is public, so every file, path and commit is public. The scan looks for:

- Windows user-profile paths (write `%USERPROFILE%` instead).
- E-mail addresses other than GitHub no-reply addresses, the `noreply@anthropic.com` co-author trailer and reserved test domains.
- Commit author and committer identities that aren't GitHub no-reply addresses.
- Anything in the **private denylist**: your real e-mail addresses, name and username forms, one per line. A denylist finding names only the entry's number and the place, never the entry.
- In a recorded fixture (`crates/lil-testkit/fixtures/`), a model, LoRA or custom-node name that isn't on the fixtures' allow-list, `crates/lil-testkit/fixtures/allow-list.txt` (QA-067).
- A **private work label**: the short name of a finding, question or ruling that only the private notes explain. Say what it means in plain words instead. `crates/lil-cli/src/dev/privacy/private_ids.rs` holds the shapes it knows and the public names it lets through; a new public name that looks like a label is added there.

The denylist is kept in two places that you keep in sync (section 6): the file `%USERPROFILE%\.lilith\privacy-denylist.txt` on your machine, and the Actions secret `LIL_PRIVACY_DENYLIST` for CI. It is never committed.

### What the guard can't do

- It can't fully stop a process that can use a full-access GitHub login on the same PC. Step 2.7 says how the login is kept away from agents, what that leaves open and what closes it.
- It trusts the passphrase prompt of `lil dev approve`. Build the `lil` you approve with from a clean checkout that agents can't write to, so a modified binary can't capture the passphrase.

---

## 2. One-time setup

Do these in order. Steps marked **browser** are done on github.com. The tools never create or change repository settings for you.

### 2.1 Owner preparation (browser, then PowerShell)

1. **Profile check.** Open your GitHub profile settings (Settings → Public profile) and look at everything public: name, bio, location, company, links and the public e-mail. Remove anything you don't want visible next to the repository.
2. **E-mail privacy.** In Settings → Emails (or the equivalent current location), turn on both:
   - "Keep my email addresses private"
   - "Block command line pushes that expose my email"

   That page also shows your no-reply address, in the form `<id>+<login>@users.noreply.github.com`.

   GitHub creates the merge commit itself when `lil dev merge` merges a PR, and it records that commit with the e-mail your account's web settings give it. No hook or pre-push scan on your PC ever sees that commit. So "Keep my email addresses private" must be on **before the first `lil dev merge`**. To verify it, merge a throwaway PR in a private repository on github.com, fetch it, and check the merge commit's author e-mail (`git log -1 --format=%ae` on that repository's `main`): it must be your no-reply address. If a commit with any other address still reaches `main`, the post-merge check flags it afterwards: its identity check (`lil dev privacy-scan --commits`) goes red and opens an issue assigned to you. By then the commit is public and a revert doesn't remove it from history, so fix the setting and consider rewriting `main` or recreating the repository.
3. **Global no-reply address.** Tell git to use it everywhere:

   ```powershell
   git config --global user.email "<id>+<login>@users.noreply.github.com"
   ```

   Every repository-local `user.email` below uses the same address. Set it **before the first commit** in every clone. The privacy scan refuses commits made with any other address.
4. **Write the denylist first.** Create `%USERPROFILE%\.lilith\privacy-denylist.txt` before anything is pushed:

   ```powershell
   New-Item -ItemType Directory -Force "$env:USERPROFILE\.lilith" | Out-Null
   notepad "$env:USERPROFILE\.lilith\privacy-denylist.txt"
   ```

   One entry per line: your real e-mail addresses, your real name in the forms it might appear, and your username forms. Matching is case-insensitive and finds the entry anywhere inside a line or path. Blank lines and lines starting with `#` are ignored. Entries shorter than 5 characters work but produce a warning, because they can match random data. The `pre-push` hook refuses every push until this file exists, and the privacy scan refuses to run without it.
5. **Rename the earlier private repository** (Settings → General → Repository name) to an archive name, so the public repository can use the name `LILITH`. Keep it private. Don't use clones of the archive for the new repository: `lil` checks that `origin` points to `github.com/<owner>/LILITH` and refuses otherwise.

### 2.2 Building the initial commit (PowerShell)

The public repository starts from one clean commit made from the tree of `plan-1-foundation`, so none of the earlier history becomes public.

In the repository that holds `plan-1-foundation`:

```powershell
$source = (Get-Location).Path
$export = "<a new, empty folder outside this repository>"
New-Item -ItemType Directory $export | Out-Null
git archive --format=tar --output="$export.tar" plan-1-foundation
tar -xf "$export.tar" -C $export
git rev-parse 'plan-1-foundation^{tree}'      # note this id
```

Then in the export:

```powershell
Set-Location $export
git init -b main
git config user.email "<id>+<login>@users.noreply.github.com"
git add -A
git update-index --chmod=+x tools/git-hooks/pre-push tools/git-hooks/pre-merge-commit
$tree = git write-tree
$tree                                          # must equal the id printed above
git ls-files -s tools/git-hooks                # both hooks must show mode 100755
```

Notes:

- Name **both** hook files. PowerShell doesn't expand `*`, so `tools/git-hooks/*` would fail.
- A Windows `git add` doesn't keep the executable bit. Without `--chmod=+x` the hooks are not executable, which would silently weaken the guard.
- If `$tree` differs from the source tree id, **stop**. Something changed in the export (line endings, a missing file, a stray file). Find out what before going on.

Next:

1. If you chose a repository name other than `LILITH`, change `repo` in `dev/merge-guard.toml` and `git add` it. With the name `LILITH`, nothing changes.
2. Compare the file lists, modes and object ids with the source. Nothing should be printed (only the `dev/merge-guard.toml` line if you edited it):

   ```powershell
   $a = git -C $source ls-tree -r plan-1-foundation
   $b = git ls-tree -r (git write-tree)
   Compare-Object $a $b
   ```
3. Make the one commit:

   ```powershell
   git status --short                            # only staged files, nothing else
   git commit -m "Initial public commit"
   ```
4. **Build `lil` in the export** and run the privacy scan with it. Don't use a `lil` built elsewhere: a `lil` from another checkout refuses to work here, and the privacy gate has to be this checkout's own build.

   ```powershell
   cargo run -q -p lil-cli -- dev privacy-scan --tree HEAD
   cargo run -q -p lil-cli -- dev privacy-scan --commits HEAD
   ```

   Both must finish with exit code 0 (`$LASTEXITCODE`). `--tree HEAD` scans every tracked file's content and path. `--commits HEAD` checks the identities of every commit. Exit 1 means findings (fix them and redo this section from the export), exit 2 means the scan couldn't run (usually a missing denylist).

### 2.3 Creating and pushing the repository (browser, then PowerShell)

1. **Browser:** create the repository `LILITH` under your account (New repository). Make it **Public**, and add no README, licence or `.gitignore`: it must start empty. (If you prefer the command line, `gh repo create <owner>/LILITH --public` does the same with your own login.)
2. Push from the export:

   ```powershell
   git remote add origin https://github.com/<owner>/LILITH.git
   git push -u origin main
   ```

   The export has no hooks installed, so the push runs no hook. That is why section 2.2 ran the scan by hand first.
3. The push to `main` starts `post-merge.yml`. Its tests run, and its judge step logs `repository creation push; nothing to compare`. That is expected for the first push only.

### 2.4 Repository settings (browser)

The names below are GitHub's at the time of writing. If a page has moved, look for the equivalent current location. Settings that aren't offered on your plan or account are a reason to stop and ask, not to skip.

**Ruleset on `main`** (Settings → Rules → Rulesets, or the equivalent current location). Create a branch ruleset, enforcement **Active**, targeting the default branch (`main`):

- **Require a pull request before merging**, with **0** required approvals. The reviewer App's approval is checked by the guard, not by the ruleset.
- Allowed merge methods include **merge commit**. `lil dev merge` uses the merge method.
- **Do not** turn on "Require linear history".
- **Do not** turn on "Require branches to be up to date before merging" (strict status checks).
- **Require status checks to pass**, with exactly these four, each from the **GitHub Actions** source: `every-push`, `pr-ready`, `protected-test-check`, `privacy-check`.
- **Block force pushes** and **restrict deletions**.
- **No bypass list.** Not even you.

If the check picker offers only checks that have already run in the repository, push a throwaway branch and open a throwaway PR first so the four names exist, then add them to the ruleset. Add the ruleset as soon as the names are available.

#### 2.4.1 The owner's approval on every merge (owner decision 2026-10-26)

`protected-test-check` fails on any PR whose head commit the reviewer App hasn't approved, and only your authentication posts that approval: in `lil dev merge` or `lil dev merge-flow`, or, for protected changes, in `lil dev approve`. An approval from `lil dev approve` also lets that commit merge once CI is green. For GitHub to refuse a merge made with the agent token that skips you, two settings of the ruleset above must hold. Agents never change them; you do, in the browser:

1. **The ruleset on `main` requires `protected-test-check`.** Settings → Rules → Rulesets → the ruleset on `main` → **Require status checks to pass** → the list of checks includes `protected-test-check`. If it doesn't, choose **Add checks**, type `protected-test-check` and add it.
2. **Its expected source is GitHub Actions.** In the same list, the source shown next to `protected-test-check` is **GitHub Actions**, not "Any source". If it says "Any source", pick **GitHub Actions** from that check's source menu. A commit status posted with any other token, the agent token included, then can't stand in for the check.

Save the ruleset (**Save changes**). The ruleset described above already has both if it was set up as written; then there is nothing to change, only to check.

Until both hold, nothing breaks: the check runs on every PR and `lil dev merge` still requires it to pass, but GitHub doesn't refuse a merge made around `lil` (for example through the API with the agent token once the other checks are green).

**Right after the PR that brought this in merges:** PRs that were already open keep the green `protected-test-check` they got from the older `lil`, so until it runs again the agent token could merge them without you. Claude starts a fresh run of the check on every open PR into `main` right after that merge, a normal CI run that changes no setting. The agent token can't press **Re-run** (it has Actions: Read only), so Claude closes and reopens each PR, which starts a new run on the same commit, or pushes a new commit to it. Each one then shows the check red until it is merged with `lil dev merge`. You can also re-run them yourself in the browser: the run's page → **Re-run all jobs**. Two cases need you:

- **A PR that stays green after its new run** already has a standing approval from the reviewer App of its head commit, for example from a merge flow that stopped before this change, or from the older merge flow, which approved every PR. Claude tells you which. Either dismiss that approval on the PR's page (the review's **…** menu → **Dismiss review**) and re-run the check, or leave it as your standing grant for that commit.
- **A PR whose head branch was deleted** can't be reopened. Claude closes it, or pushes to it when the branch still exists elsewhere.

**An approval is a standing grant for its commit.** While `protected-test-check` on that commit is green, anyone who can call GitHub's merge API can merge it once the other checks are green. Dismissing the approval doesn't change that by itself: a dismissal starts no run of the check, so it stays green until it runs again. So `lil dev merge` and `lil dev merge-flow`:

- ask nothing while another required check has already failed on the commit;
- before they ask for your authentication, wait (up to 100 minutes, with nothing unlocked) until every other required check is green, then read the PR again, and wait again (within the same 100 minutes) if a check isn't green on that second read; a failure, a moved head, a PR that is no longer open, Ctrl+C during the wait or the wait running out asks nothing, and from the end of the wait until you have authenticated, Ctrl+C ends `lil` at once (owner decision 2026-10-27);
- after you authenticate, check again (waiting up to 20 minutes) that every other required check is green, and post the approval only then; a failure, Ctrl+C or the wait running out before that posts nothing;
- when they stop without merging after posting it (a CI failure, the 20-minute wait running out, a moved head, an error, Ctrl+C or an internal error), dismiss the App's approvals of that commit (one you gave with `lil dev approve` included), re-run `protected-test-check` so that it reads the dismissal, and wait (up to 20 minutes) until it reports failure. Only then do they say GitHub refuses that commit. If it isn't red yet, the message says so ("isn't red yet"): until it is red, anyone who can call GitHub's merge API, the agent token included, can merge that commit, so don't merge that PR from the browser, and check that the check ends red. If it also says the check "couldn't be re-run", re-run it yourself at the address it gives and check that it ends red. If GitHub shows the PR merged by then, nothing is withdrawn and the message says so; a PR closed without a merge still has the approval dismissed, so a reopened PR's check fails until you authenticate a merge again;
- in a batch (`lil dev merge-flow <PR> <PR>... --dir <folder>`; owner decision 2026-11-29: one authentication per batch), do all of this for each PR in turn, in the order given. At most one approval posted by the batch stands at a time: the next PR's approval is posted only after the PR before it merged, and the first PR that doesn't merge has its approval withdrawn as above and stops the batch, so no later PR is approved by it. An approval you gave a PR's commit earlier with `lil dev approve` still lets that commit merge, batch or not. If an internal error stops the batch while it withdraws an approval, its report says the approval may still stand and how to dismiss it. Your one authentication keeps the key unlocked for the whole batch: typically about one guard re-run (4 to 5 minutes) per PR, and at worst about an hour per PR (up to 20 minutes for the other checks, 20 for `protected-test-check` and 20 for a withdrawal).

If the message says the approval may still stand, dismiss it on the PR's page (the review's **…** menu → **Dismiss review**), then re-run `protected-test-check` (the run's page → **Re-run all jobs**) and check that it ends red.

To stop a merge, press Ctrl+C once and wait for lil's last message; a second Ctrl+C only stops the wait for the red check. Don't close the window while it runs: closing the console window, logging off, sleep or killing the process can't be caught, and then the approval stays until you dismiss it and re-run the check as above.

What it doesn't cover:

- The workflow file a PR's check runs comes from the PR, so a PR that changes `.github/workflows/ci-guard.yml` changes its own check. The agent token can't push workflow changes (section 7, check 4), and the post-merge check judges every push to `main` from `main` and flags a merged PR without the App's approval of its head.
- Your own full-access login (gh's stored login, git's stored login) can change the ruleset, bypass it or push a workflow change. The guarantee holds only while agents use nothing stronger than the agent token (section 2.7).

**If every PR stays red.** Every merge now depends on the reviewer App (its key, an installation token and its Actions write permission for the re-run) and on CI reading the PR's reviews. If a change on `main` breaks that (a bug in `lil dev guard --pr`, a change to GitHub's reviews API or to the workflow token's permissions), every PR shows `protected-test-check` red, including the PR that fixes it. To get out:

1. In the ruleset on `main`, remove `protected-test-check` from the required checks.
2. The fix changes protected guard code, so approve it on its own: `lil dev approve <PR>` (it needs no CI).
3. Merge it with the PR page's **Merge pull request** button. `lil dev merge` can't merge it: it reads `protected-test-check` from `dev/merge-guard.toml` and waits on it. The post-merge check then finds the App's approval of the PR's head.
4. Add `protected-test-check` back to the ruleset at once, with source GitHub Actions.

While the check is removed, GitHub doesn't refuse merges made around `lil`. A check that is red only because it read the reviews just before the approval landed is cured by running the merge again.

**Other settings:**

1. **Pull requests restricted to collaborators** (Settings → General, pull request creation, or the equivalent current location).
2. **Fork-workflow approval:** Settings → Actions → General → fork pull request workflows → **Require approval for all outside contributors**.
3. **Secret scanning push protection:** on (Settings → Advanced Security / Code security, or the equivalent current location).
4. **Default workflow token read-only:** Settings → Actions → General → Workflow permissions → **Read repository contents and packages permissions**.
5. **Allow GitHub Actions to create pull requests: on.** It is the checkbox just below the previous setting. GitHub labels it "Allow GitHub Actions to create and approve pull requests". It is needed so the post-merge check can open a revert PR. A workflow's approval never counts toward the guard, because only the reviewer App's approval does. With it off, the post-merge check still opens the issue, and says it couldn't open the PR. You can set 4 and 5 together with your own login:

   ```powershell
   gh api -X PUT repos/<owner>/LILITH/actions/permissions/workflow -f default_workflow_permissions=read -F can_approve_pull_request_reviews=true
   ```

   (The `can_approve_pull_request_reviews` field is the same setting as the checkbox. Setting it to `false` would stop revert PRs.)
6. **The denylist secret.** Settings → Secrets and variables → Actions → **New repository secret**, named `LIL_PRIVACY_DENYLIST`, with the **whole contents** of the denylist file as its value. It must be a repository secret, not an environment secret. From the command line with your own login:

   ```powershell
   Get-Content -Raw "$env:USERPROFILE\.lilith\privacy-denylist.txt" | gh secret set LIL_PRIVACY_DENYLIST --repo <owner>/LILITH
   ```

   Secrets can't be read back, so keep the file as the master copy. A missing or empty secret makes `privacy-check` and `privacy-check-pr` fail. Pull requests from forks never receive secrets, so they fail those checks by design.
7. **Issues, collaborators only.** Open issues to collaborators only:
   - If Settings → General offers a "collaborators only" choice for issues, use it.
   - If it doesn't, use an interaction limit: Settings → Moderation options → Interaction limits (or the equivalent current location) → limit to repository collaborators, for **6 months**, the longest duration offered. The limit lapses by itself. **Renew it before it ends**, and put the date in your calendar: after that, anyone can open issues again.

   CI-opened revert issues are assigned to you. If you ever expect a revert issue and don't find one, look at the post-merge run itself, which shows red.

### 2.5 Creating the reviewer GitHub App (browser, then PowerShell)

The reviewer App is the second identity that approves protected changes. Agents can't act as it.

1. **Browser:** Settings → Developer settings → GitHub Apps → **New GitHub App**.
   - **Name:** `lilith-reviewer`. (App names are unique across GitHub. If it's taken, pick another. The name you pick goes into `reviewer_app_slug` in `dev/merge-guard.toml`, a protected change.)
   - **Homepage URL:** any URL, for example the repository's.
   - **Webhook:** turn **Active** off.
   - **Repository permissions:** **Pull requests: Read and write**, **Contents: Read-only**, **Actions: Read and write**. (Metadata read-only is added automatically.) Nothing else. Actions write is there so that an approval re-runs the guard check: `protected-test-check` runs only on pull request events, so its run for a commit happened before your approval and failed. Right after posting the approval, `lil dev approve` asks GitHub to re-run that run; the re-run reads the reviews again and passes. The App uses this permission for nothing else.
   - **Where can this GitHub App be installed?** **Only on this account**.
   - Create the App.
2. On the App's settings page, note the **App id** (a number). Under Private keys, **Generate a private key**. A `.pem` file downloads.
3. **Install the App** (the App's Install App page): choose your account, **Only select repositories**, and pick `LILITH`. After installing, the address of the installation's page ends in the **installation id** (a number, `.../settings/installations/<number>`). Note it.
4. **Run `lil dev reviewer-setup`** from **PowerShell or Windows Terminal**, not from mintty (Git Bash's default terminal), where the hidden passphrase input can hang. Run it in a checkout where `lil` was built (the export, or the fresh clone from 2.6):

   ```powershell
   cargo run -q -p lil-cli -- dev reviewer-setup
   ```

   It asks for the App id, the installation id, the path to the `.pem` and a passphrase (at least 12 characters, typed twice). It writes the key, encrypted with that passphrase, to `%USERPROFILE%\.lilith\reviewer\app-key.age`. It only runs at a real terminal. Keep the passphrase somewhere safe: if it is lost, generate a new private key on the App's page, delete the old one there, and run `reviewer-setup` again.
5. **Delete the `.pem` yourself.** `lil` never deletes or changes it. Delete it permanently (Shift+Delete, or empty the Recycle Bin) and check the Downloads folder for copies.

**If the App was created before it needed Actions write** (it then has only Pull requests and Contents), add the permission once. Nothing on your PC changes: the key, the App id and the installation id stay the same.

1. **Browser, the App's settings:** Settings → Developer settings → GitHub Apps → `lilith-reviewer` → **Edit** (or the equivalent current location) → **Permissions & events** → **Repository permissions** → **Actions** → **Read and write** → **Save changes** at the bottom of the page.
2. **Browser, the installation:** the installation must accept the new permission before it applies. Open the installation's page (Settings → Applications → Installed GitHub Apps → `lilith-reviewer` → **Configure**; its address ends in the installation id). A **Review request** banner at the top says the App asks for new permissions. Click it, check that the only addition is Actions read and write, and **Accept new permissions**.

Until the installation accepts, `lil dev approve` still posts approvals, then prints the warning described in section 3 ("the reviewer app's installation hasn't granted Actions: Read and write") and you re-run the check by hand.

**The App's slug.** An approval counts only from the App's login, `<reviewer_app_slug>[bot]`, and from no other account, a person's included. `lil dev approve` asks GitHub which App the key belongs to (`GET /app`, signed with the App's own key) before it asks for a token. It prints `reviewer App slug: <slug>` and refuses, approving nothing, when that slug isn't `reviewer_app_slug`. If you rename the App and its slug changes, set `reviewer_app_slug` to the slug `lil dev approve` printed (a protected change).

### 2.6 Creating the agent token (browser, then PowerShell)

1. **Browser:** Settings → Developer settings → Personal access tokens → **Fine-grained tokens** → Generate new token.
   - **Resource owner:** your account.
   - **Repository access:** only select repositories → `LILITH` only.
   - **Repository permissions:**

     | Permission | Access |
     | --- | --- |
     | Contents | Read and write |
     | Pull requests | Read and write |
     | Issues | Read and write |
     | Actions | Read |
     | Checks | Read |
     | Metadata | Read |

     **No** Administration. **No** Workflows. Nothing else.
   - **Expiration:** set one. Note the date: section 5 needs it.
2. Make a **fresh clone** of the public repository. It becomes the agents' working folder:

   ```powershell
   git clone https://github.com/<owner>/LILITH.git <work folder>
   Set-Location <work folder>
   git config user.email "<id>+<login>@users.noreply.github.com"
   ```

3. In that clone, from a real terminal:

   ```powershell
   cargo run -q -p lil-cli -- dev agent-token set
   cargo run -q -p lil-cli -- dev install-hooks
   ```

   `agent-token set` reads the token without echo, then asks for the expiry date GitHub showed (`YYYY-MM-DD`, or `none`). It stores the token in Windows Credential Manager as `LILITH-dev/github/agent-token`. `install-hooks` sets `core.hooksPath` to `tools/git-hooks` and makes git in this clone use only the agent token. Check with `lil dev agent-token status`, which shows the first four characters and the expiry you entered.

### 2.7 Keeping the full-access login away from agents

Agents must have no credential stronger than the agent token. Step 2.6 gives git that token. This step covers the other door: the GitHub CLI (`gh`), which uses whatever login is stored for the Windows user.

**Agents push and call GitHub with the agent token only** (owner decision 2026-10-26). Your own `gh` login keeps its full rights for your own work, and agents never use it. That is what the merge gate in section 2.4.1 relies on: GitHub refuses a merge into `main` that you didn't authenticate when it comes from the agent token, not when it comes from your admin login.

Your full-access login can stay on the PC when other projects need it. This repository then relies on the following, in layers:

1. **git here uses only the agent token.** `lil dev install-hooks` (step 2.6) sets a repo-local credential helper, so pushes and fetches in this clone never use the stored full-access login.
2. **Agents can't run `gh` directly.** The project's Claude Code settings (`.claude/settings.json`) deny `gh`, `gh.exe` and a path to either, in both the Bash and PowerShell tools, including inside compound commands (`cd x && gh ...`). Agents use `lil dev gh -- <gh arguments>` instead. It runs `gh` with the agent token in the child process only, never your login, and refuses merge, auth and write API calls (see `lil dev gh --help` for what it allows). The older narrower rules (`gh pr merge`, `gh auth token` and so on) stay in the list as a second layer.
3. **GitHub's ruleset on `main` has no bypass list** (section 2.4), so no account without admin rights can push to `main` or merge without the required checks. An admin login, yours included, can still edit or switch off the ruleset itself, and then merge.
4. **The settings file is a protected path.** Changing the deny rules needs your approval of the pull request (`lil dev approve`).

**What this does not stop.** The deny rules read the command text an agent writes, not the program it ends up running. They don't stop a script or subprocess that calls `gh` (`bash -c`, `pwsh -c`, `cmd /c`, `env gh`, Python), a copy of `gh.exe` under another name, or a program that reads the stored login directly (gh's own config file or the Windows Credential Manager entry) and calls the GitHub API. **Your login remains reachable to a determined process running as the same Windows user.** Such a process could do anything your login can do: change repository settings, edit or switch off the ruleset, push a workflow change, and then land code on `main`. The ruleset stops it only while it uses nothing stronger than the agent token. The rules guard against a plain command and an agent's habits, not against an agent that goes around them.

**Owner-only work** (settings, App and token pages, anything needing your login) is best done in the browser, not through an agent session.

#### Stronger isolation (optional)

Choose one of these if the gap above is not acceptable.

**Option A: a separate Windows account for agent sessions.** This is the complete fix. Create a standard (non-administrator) Windows account used only for agent work, and run Claude Code, the clone and the agent token from that account. Don't sign in to GitHub there. The credentials in your own account are in a different profile and are not readable from it. Do step 2.6 again inside that account.

**Option B: log the full-access login out of this PC.** Only if no other project on this PC needs it, and only after step 2.6 works.

1. Log `gh` out:

   ```powershell
   gh auth logout --hostname github.com
   gh auth status          # should say you are not logged in
   ```

2. Remove the Git Credential Manager entry for github.com: open Windows Credential Manager (search for it in the Start menu), choose **Windows Credentials**, find `git:https://github.com` under Generic Credentials, expand it and choose **Remove**. Leave the `LILITH-dev/github/agent-token` entry alone: that is the agent token.
3. From then on, do owner-only work in the browser and keep any personal full-access login off this PC.

---

## 3. Everyday use

### What agents do

1. Work in the fresh clone, on a branch (never `main`).
2. Push the branch (the hooks run the privacy scan on every push) and open a pull request, as a draft or ready.
3. Mark it ready, wait for the four checks, then tell the owner the PR is ready to merge.

Agents never run `lil dev approve` or `lil dev merge`: the owner runs both, from a separate clean checkout of `main` (owner decision; standing rule since the rename, recorded 2026-10-21). Agents also never run `gh` directly (they use `lil dev gh`), never push to `main` and never use `--no-verify`. The project's Claude Code settings deny those, and the hooks, the ruleset and the post-merge check back that up.

### What the owner does

You run every merge (owner decision; standing rule since the rename, recorded 2026-10-21). To merge, in the same clean checkout described in step 2 below, updated first (`git pull --ff-only`):

```powershell
cargo run -q -p lil-cli -- dev merge <PR>
```

It reads the PR's head commit, its files, its protected changes and CI on that commit. If another required check has already failed on that commit, it asks nothing and says which. Otherwise it first waits, up to 100 minutes, until every other required check is green on that commit. Nothing is unlocked or asked during that wait, so you can start it on a fresh push and leave it; Ctrl+C stops it safely (owner decision 2026-10-27). Then it reads the PR again. If a check isn't green on that second read (a green run re-run, say), it waits again within the same 100 minutes. Only then does it show you what it read and ask for your authentication (Windows Hello when enrolled, else the reviewer key's passphrase; `--passphrase` skips Windows Hello). If the PR's head moved during the wait, the PR is no longer open or a check failed, it stops, asks nothing and says which. From the end of the wait until you have authenticated, Ctrl+C at the Merge window, Windows Hello or the passphrase prompt ends `lil` at once; nothing is approved or merged. After your authentication it checks that the other checks are still green, and only then posts the reviewer App's approval of that commit, protected files or not, re-runs `protected-test-check`, waits for it and merges the commit, pinned to it (owner decision 2026-10-26). Before that, `protected-test-check` is red on every PR: that is expected. If it stops without merging after posting the approval, it withdraws the approval as section 2.4.1 describes and says exactly what holds. `lil dev merge-flow` does the same, with an agent's summary and an independent audit shown first.

**A batch of PRs, one authentication** (owner decision 2026-11-29: one authentication per batch). `lil dev merge-flow <PR> <PR>... --dir <folder>` merges up to 8 PRs, in the order given, after one Windows Hello or passphrase authentication:

```powershell
cargo run -q -p lil-cli -- dev merge-flow <PR> <PR> <PR> --dir <folder>
```

- Each PR's summary is `<folder>/pr-<N>-summary.txt` and its audit `<folder>/pr-<N>-audit.txt`. A missing file refuses before anything is read from GitHub. `--dir` also takes a single PR; two or more PRs need it, and `--summary` and `--audit` don't go with it. `--passphrase` works as for one PR. With a single PR, `--dir` still cuts the texts as a batch does, so a long audit is cut (the cut says so); `merge-flow <PR> --summary <file> --audit <file>` shows it whole.
- Before you are asked, nothing is unlocked. A PR whose required check failed, before or during the wait, whose head moved or that is no longer open is left out, alone, with a line saying why; the others go on. So is a PR that changes a file an earlier PR of the batch changes (a rename changes both its paths, and paths that differ only in letter case are one file): its CI ran on a `main` without that PR, so merge it in a later batch, after rebasing. A PR that changes `dev/protected-paths.txt` or `dev/merge-guard.toml` is the last of its batch: every PR after it is left out the same way, since once it merges a later PR's protected changes may be more than you were shown. The wait for CI covers the whole batch within the same 100 minutes. If no PR is left, nothing is asked.
- The Merge window (or the passphrase prompt) then shows each PR that is left, in order: its facts, the agent's summary, the audit. Above them, one line per PR says how many protected files it changes (never cut). The passphrase prompt names only the PRs left. With many PRs, each summary and audit is cut shorter (the whole batch shows at most 24,000 characters of them), and each cut says so.
- After your authentication the PRs go one at a time, in order, each as for one PR: the other checks, the approval, `protected-test-check`, the merge. The first PR that doesn't merge (one GitHub reports as not mergeable once the PR before it merged included) has its approval withdrawn as section 2.4.1 describes, and the batch stops there. Ctrl+C before your authentication asks nothing; after it, it stops the PR in progress and withdraws its approval.
- At the end there is a line for each PR: merged (with its merge commit), not merged and why, never approved, or left out and why.

At most one approval posted by the batch stands at a time; an approval you gave earlier with `lil dev approve` still lets its commit merge, as section 2.4.1 says. The key stays unlocked for the whole batch: typically about one guard re-run (4 to 5 minutes) per PR, and at worst about an hour per PR (up to 20 minutes for the other checks, 20 for `protected-test-check` and 20 for a withdrawal).

You can still approve protected changes on their own first, with `lil dev approve`, as below.

To approve a protected change:

1. Read what changed. `lil dev approve` lists the protected files, but not their contents, so look at the diff of those files in the PR on GitHub first.
2. In **PowerShell or Windows Terminal** (not mintty), run it in a clean checkout of `main` that agents can't write to. A separate clone used only for this works well. Update it first:

   ```powershell
   git status --short            # must print nothing
   git pull --ff-only
   cargo run -q -p lil-cli -- dev approve <PR>
   ```

   It prints the commit and the protected changes, then asks `(y/N)`. If you answer `y`, it asks for the reviewer key's passphrase, prints the App's live slug (`reviewer App slug: ...`; see "Renaming the App" in section 2.5), then posts one approving review from the App, pinned to that exact commit. It needs a GitHub token to read the PR, so run it where the agent token is stored (`lil dev agent-token status`), and the key file from 2.5 has to be on that PC.
3. Right after posting, `lil dev approve` asks GitHub to re-run every red `protected-test-check` run of this PR for that commit and says so ("Asked GitHub to re-run protected-test-check (workflow runs ...)"). It only touches this PR's runs from this repository, never a fork's, and never runs waiting for a maintainer's approval (`action_required`). If a run is still going, it first waits for it to finish, for up to a minute. The re-runs see your approval and turn green within a few minutes. If the check had already passed, it says so and re-runs nothing. Then run `lil dev merge <PR>`.

   If it prints **"Approval posted, but the guard check is still running; it will most likely read your approval when it finishes. If it ends red, re-run it: ..."**, a run was still going after the minute. GitHub re-runs only finished runs, so `lil` leaves it alone. Usually it reads your approval and ends green. If it ends red, re-run it as below.

   If it prints **"Approval posted, but the guard check couldn't be re-run automatically (...). Re-run it in the browser: ..."**, the approval is posted and only the re-run is missing. Open the address it gives, which is the check's run or the PR's checks page, signed in as yourself, and use **Re-run jobs** → **Re-run all jobs** on each red `protected-test-check` run (the "CI: protected-test check" workflow). Don't push a new commit just to trigger it: a new commit needs a new approval. The reason in brackets says what to fix for next time:

   | Reason (shortened) | What to do |
   | --- | --- |
   | "GitHub refused the installation-token exchange with HTTP 403/422: ...; the reviewer app's installation has probably not granted Actions: Read and write" | GitHub's own message comes first. Usually it means the permission is missing: add it (section 2.5, the part about an App created before it needed Actions write), and accept it on the installation. |
   | "GitHub refused to re-run guard run ...: ... HTTP 403 ..." | Usually the same missing permission, or the request was accepted on the App but not yet on the installation. Check both pages from section 2.5. |
   | A refused re-run of a run that is about a month old | GitHub re-runs only runs from the last 30 days or so, and the browser can't re-run it either. Push a new commit to the PR (an empty one is enough: `git commit --allow-empty -m "run checks"`); it starts a fresh run, and that commit needs a new `lil dev approve <PR>`. |
   | "no `pull_request` run of ci-guard.yml was found for PR #..." | The run hasn't been created yet or GitHub didn't list it. Check the PR's checks page: if the check is there and red, re-run it; if it's still running, wait. |
   | "guard run ... ended as action_required and isn't re-run" | The run waits for a maintainer's approval to start at all. Approve it on the run's page, or close it and push from a branch of this repository. |

   If it says **"the PR head moved after it"**, a commit was pushed while you approved. The approval doesn't count for the new commit: run `lil dev approve <PR>` again.

   The App's installation token lives only while `lil dev approve` runs: it is revoked when the command ends, also after an error. If you stop the command with Ctrl+C (for example during the minute's wait), it can't revoke the token, which then stays valid until it expires on its own, within an hour.

An approval covers one commit. If anything is pushed to the PR after you approve, the old approval no longer counts and you will be asked again.

### What a refusal means

`lil dev merge` says in plain words which condition failed, and merges nothing.

| What it says (shortened) | What it means | What to do |
| --- | --- | --- |
| "Protected files changed and the reviewer app hasn't approved this exact commit: ..." | The PR changes protected files and the App hasn't approved this commit, or approved an older one. | The owner runs `lil dev merge <PR>` again, which posts the approval after authentication, or `lil dev approve <PR>` first. Agents don't retry. |
| `protected-test-check` red with "Not approved: lilith-reviewer[bot] hasn't approved ..." | The App hasn't approved the PR's current head commit. Expected on every PR until you merge it. | Nothing: `lil dev merge <PR>` posts the approval after your authentication and re-runs the check. After a new push, the old approval no longer counts. |
| "The PR's head moved after the checks passed, so GitHub refused the pinned merge." | A commit was pushed between the check and the merge. Nothing was merged. | Run `lil dev merge <PR>` again. If the PR has protected changes, it needs a fresh approval of the new head. |
| "CI check ... hasn't reported for ... yet" / "is still running" / "finished as failure, not success" | A required check hasn't run, hasn't finished or failed on that exact commit. | Wait, or fix the failure and push. `every-push` and `privacy-check` start on a push, while `pr-ready` and `protected-test-check` start on PR events. A draft PR fails `pr-ready` on purpose: mark it ready for review. `pr-ready` reports only once both `pr-ready-rust` and `pr-ready-qt` have finished, so while they run it shows as not reported: watch those two jobs for progress. After a re-run on the same commit, a reopened PR or a draft marked ready, GitHub shows `pr-ready`'s earlier failure until the new run reports; while a newer run of its workflow is in progress on that commit, `lil` reads that failure as pending ("pending (a newer run is in progress)") and waits, never as passed. Any newer unfinished run of the same workflow on the same commit holds the failure as pending, even one that never reports this check or sits queued: until that run finishes or the wait runs out, never as passed. For "Re-run failed jobs" (a new attempt of the same run), `lil` relies on GitHub's attempt fields (the run's check suite and its `run_started_at`, which GitHub resets on a re-run); if they don't behave as documented, `lil` reads the earlier failure, as before (it fails safe): wait for the re-run to finish, then run the merge again. |
| "The git hooks aren't installed ..." or "The agent credential helper isn't installed ..." | This clone isn't set up, or someone changed `core.hooksPath` or the credential helper. | Run `lil dev install-hooks` in the clone. Nothing was contacted. |
| "Privacy scan (QA-086): this push is refused." (from the `pre-push` hook), or `privacy-check` red | The scan found a user path, a stray e-mail address, a commit identity that isn't a no-reply address, or a denylist entry. Denylist findings give only the entry's number and the place. | Remove or replace each finding and **rewrite the commits that hold it** (amend or rebase): the scan covers every commit of the branch, so a later clean commit doesn't help. Set the clone's `user.email` to the no-reply address. Don't use `--no-verify`. |
| "privacy denylist not found; see docs/dev/merge-guard.md" or "privacy denylist has no entries ..." | No denylist was found, or the first one found has no entries: the file `%USERPROFILE%\.lilith\privacy-denylist.txt` is missing or empty, or `LIL_PRIVACY_DENYLIST` is set to nothing useful. | Create it (section 2.1, step 4). In CI, a missing or empty secret fails the same way: section 6. |
| "Pushes to main go through `lil dev merge <PR>`." | Someone tried to push to, or merge locally into, `main`. | Open a PR and use `lil dev merge`. |
| "The PR is a draft", "is closed", or "targets ..., not main" | The PR can't be merged as it is. | Mark it ready, reopen it, or retarget it. |
| "Couldn't finish the checks, so the merge is refused: ..." or "No GitHub access ..." | GitHub or git couldn't be reached, or the agent token is missing, expired or rejected. | Retry. If it persists, check `lil dev agent-token status` and section 5. Nothing is ever merged when a check can't be made. |
| "The merge request to GitHub failed ... It may or may not have merged" | The merge call failed halfway. | Look at the PR on GitHub before trying again. |
| "this lil was built for ...; run it from there ..." or "lil refuses to run with GIT_DIR set ..." | `lil` was built in a different checkout, or git's `GIT_DIR` or `GIT_WORK_TREE` variables are set. | Build and run `lil` in the checkout you are working in (`cargo run`), and unset those variables. |

`lil dev approve` has its own refusals:

| What it says | What to do |
| --- | --- |
| "only runs at a real terminal" | Run it from PowerShell or Windows Terminal, not from a script or an agent session. |
| "there is no reviewer key at ...; run `lil dev reviewer-setup` first" | Do section 2.5 on this PC. |
| "nothing protected to approve" | The PR changes no protected file. `lil dev merge <PR>` posts the approval every merge needs when you authenticate. |
| "wrong passphrase; nothing was posted" | Try again. |
| "the PR head moved since the summary; nothing was approved" | The PR changed while you read it. Run `approve` again and read the new summary. |
| "PR #... is closed / a draft / targets ..." | Fix the PR first. |

---

## 4. When CI opens a revert PR and an issue

### What it means

Every push to `main` is checked after the merge. If a commit reached `main` without a merged PR, or a protected change reached it without the reviewer App's approval of the PR's final head commit, or the tests on the pushed commit failed, then `post-merge-check` goes red and opens:

- a branch `revert/<first 7 characters of the new main>...`;
- a **pull request** into `main` that reverts everything main took in that push;
- an **issue assigned to you**, with the verdict in plain language.

It is a warning that something got past the earlier layers, which should be rare. If the revert can't be made automatically (a conflict), only the issue is opened, and it says so. If `main` has been rewritten, or has no `lil` to judge with, it opens a plain issue and the run stays red. A **cancelled** post-merge run can stop before judging. Treat a cancelled run on `main` as something to look at by hand.

### Getting checks on the revert PR

The revert PR is opened with the workflow's own token, and GitHub starts no workflows for events caused by that token. So the revert PR has **no checks**, and `lil dev merge` won't merge it. To get them:

- **Push an empty commit** to the revert branch, as yourself, using a clone with the no-reply address set:

  ```powershell
  git fetch origin
  git switch revert/<branch name from the PR>
  git commit --allow-empty -m "run checks"
  git push
  ```

  A push starts all four required checks. The agents' clone can do this with the agent token. If GitHub refuses the push, push it with your own login from another PC.
- Closing and reopening the PR only starts the checks that run on pull request events (`pr-ready`, `protected-test-check`). `every-push` and `privacy-check` run on pushes, so closing and reopening alone leaves the PR short of two required checks. Use the empty commit.

### Merging or closing it

1. Read the issue. It names the commit and says what was flagged.
2. **Decide whether the change should stay on `main`.**
   - **Revert it:** get the checks as above. A revert of a protected change is itself a protected change, so it needs `lil dev approve <PR>` from you. Then run `lil dev merge <PR>`.
   - **Keep it:** close the revert PR with a short comment saying why, and close the issue. If a protected change went in unapproved, think about why before closing. The usual causes are an approval of an earlier commit, or a merge that wasn't made through `lil dev merge`.
3. If only an issue was opened, revert by hand: make a branch, `git revert`, open a PR, and merge it the usual way.

A flagged push is not flagged again by later pushes. Each post-merge check judges only its own push.

---

## 5. Rotating the agent token

The agent token has an expiry. `lil` doesn't enforce the date (it only records what you entered and shows it in `lil dev agent-token status`), so GitHub rejecting the token is how you'll find out. Put the date in your calendar well before it.

**Rotate before it expires:**

1. **Browser:** Settings → Developer settings → Personal access tokens → Fine-grained tokens. Generate a new token with the same settings as section 2.6, or regenerate the existing one if GitHub offers it. Set a new expiry.
2. In the agents' clone, from a real terminal:

   ```powershell
   cargo run -q -p lil-cli -- dev agent-token set
   ```

   It says a token is already stored and asks `Replace it? (y/N)`. Answer `y`, paste the new token and enter the new expiry date.
3. Check it: `cargo run -q -p lil-cli -- dev agent-token status`, and try `lil dev gh -- pr list`.
4. **Browser:** delete the old token.

**If it expires:** every GitHub call agents make fails: `lil dev merge` refuses ("No GitHub access" or "Couldn't finish the checks"), pushes through the credential helper fail to authenticate, and `lil dev gh` fails. Nothing becomes less safe, since a check that can't be made is a refusal, but work stops until you rotate. CI is not affected, because it uses its own workflow token. The reviewer App's key doesn't expire, so approvals keep working, except that `lil dev approve` also needs a stored token to read the PR.

To remove the token completely (for example if it leaked), run `lil dev agent-token clear`, delete it on GitHub, and create a new one.

---

## 6. Maintaining the privacy denylist

- **Add entries** to `%USERPROFILE%\.lilith\privacy-denylist.txt`: one per line, any new e-mail address, name form or username form. Matching is case-insensitive and finds the entry anywhere. Lines starting with `#` and blank lines are ignored. Don't make entries shorter than 5 characters unless you accept the warning.
- **Never commit it.** It holds exactly what the repository must not contain. Keep it out of any folder that is, or will be, tracked. The scan never prints an entry: it names only the entry's number (counted among non-blank, non-comment lines) and the file and line.
- **Keep the file and the secret in sync.** CI reads the secret, not your file. After every change, update the secret with the whole file (the command is in section 2.4, step 6, or use the secret's page in Settings → Secrets and variables → Actions). A secret can't be read back, so the file is the master copy. If the two differ, local pushes and CI will disagree.
- **Careful with `LIL_PRIVACY_DENYLIST` on your own PC.** When that environment variable is set and not blank, `lil` uses it and ignores the file.
- **After adding an entry,** check whether the public history already contains it:

  ```powershell
  cargo run -q -p lil-cli -- dev privacy-scan --tree HEAD
  cargo run -q -p lil-cli -- dev privacy-scan --commits HEAD
  ```

  A single revision means its whole history. Findings in `main` can't be removed with a normal PR: treat that as an incident, and decide with care whether to rewrite history.
- If `privacy-check` fails with "The LIL_PRIVACY_DENYLIST secret is missing or empty", the secret was deleted, renamed or emptied. Set `LIL_PRIVACY_DENYLIST` again.

---

## 7. First run

The dry runs against the public repository prove the guard works before real work depends on it. Fill the table in through a PR merged with `lil dev merge`. The record lives on a follow-up branch, since `main` holds the guard.

The dry runs, each with the expected outcome:

1. **A protected change is refused, then approved, then merged.** On a branch `guard-dry-run`, change only a comment in `test-params.toml` and open a PR. `protected-test-check` fails. `lil dev merge <PR>` refuses with the "Protected files changed and the reviewer app hasn't approved this exact commit" message. The owner runs `lil dev approve <PR>`, which re-runs the check, the check passes, and `lil dev merge <PR>` merges. Repeat it once with a PR opened as a **draft**: open it as a draft, wait for `protected-test-check` to fail, mark it ready for review, then approve and merge as before. Marking it ready must not add a second `protected-test-check` run for the commit (only `pr-ready` runs again), and the merge must not be refused for a cancelled check.
2. **A stale approval is refused.** On a second throwaway PR, approve it, then push one more commit. The old approval no longer counts and the merge is refused. Close or delete the throwaway branches.
3. **A privacy dry run.** On a throwaway branch, add a file that contains a Windows profile path with a name that isn't a placeholder. The `pre-push` hook refuses the push. To see `privacy-check` go red as well, push the same branch once from a clone that has no hooks installed (your own clone, not the agents'). Never merge it, and delete the branch afterwards: the commit is public while it exists.
4. **An agent-token check.** With the agent token, push a change under `.github/workflows/` to a throwaway branch. GitHub rejects it, since the token has no Workflows permission.
5. **The post-merge check.** The first merged PR is followed by a green `post-merge-check` on `main`.

| Date | Check | URL | Outcome |
| --- | --- | --- | --- |
| 2026-10-15 | 1. Protected change refused, approved, merged | https://github.com/<owner>/LILITH/pull/1 | `lil dev merge` refused until the App approved the exact head; merged after approval. Merge commit author is the no-reply address. |
| 2026-10-15 | 1. (draft variant) | — | Not run yet. |
| 2026-10-15 | 2. Stale approval refused | https://github.com/<owner>/LILITH/pull/1 | A push after the approval made `lil dev merge` refuse ("hasn't approved this exact commit"); re-approved and merged. |
| 2026-10-15 | 3. Privacy dry run | — (nothing reached GitHub) | `pre-push` refused a commit with a non-placeholder profile path; the finding was masked. Run against the first instance of this repository, before it was recreated. |
| 2026-10-15 | 4. Agent-token workflow push | — | GitHub rejected a workflow-file push made with the agent token ("without `workflow` scope"). Workflow changes are pushed by the owner. |
| 2026-10-15 | 5. Post-merge check | https://github.com/<owner>/LILITH/actions/workflows/post-merge.yml | Green on `main` after each merge, including the identity check. |
| 2026-10-15 | Found and fixed | https://github.com/<owner>/LILITH/pull/2 | The ruleset refused a merge because an approval-triggered run cancelled the original `protected-test-check`, leaving a cancelled result next to a passing one. Fixed by one guard run per head and `lil dev approve` re-running it; confirmed on https://github.com/<owner>/LILITH/pull/3, where the approval re-ran the check automatically. |
| 2026-10-15 | Found and fixed | — | A GitHub-created merge commit used the account's web e-mail before "Keep my email addresses private" was in effect. The repository was recreated from a clean commit, and the post-merge identity check was added so this is flagged automatically. |
