// The Changes panel against a real repository in the chat's folder: Staged and Changes with their counts and letters,
// a file's diff, stage, unstage and discard per file and all (discard asked in the one dialog), the commit box saying
// what it takes ("Commit 2 staged" or "Commit all") and committing only what is staged, the branch menu (switch with
// changes, a new branch through the dialog), the "…" menu's fetch, the history a page at a time, a commit's files and
// diff, and undoing the last commit. Needs the same variables as plan-agent.cjs; E2E_WORK_DIR becomes a fresh repository
// with a bare remote beside it, and E2E_PICK_FOLDER names the same folder.
const { execFileSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

module.exports = async (h) => {
  const { js, click, until, wait, hover } = h;
  // a toast left over from an earlier step would sit over the commit box
  const shot = async (...a) => { await js(`document.querySelector("#toast").innerHTML = ""`); await h.shot(...a); };
  const { work } = require("./fake-setup.cjs").prepare();
  const remote = `${work}.remote.git`;
  fs.rmSync(remote, { recursive: true, force: true });
  const git = (...a) => execFileSync("git", a, { cwd: work, encoding: "utf8" });
  const put = (f, text) => { fs.mkdirSync(path.dirname(path.join(work, f)), { recursive: true }); fs.writeFileSync(path.join(work, f), text); };
  const read = (f) => fs.readFileSync(path.join(work, f), "utf8");
  execFileSync("git", ["init", "-q", "--bare", "-b", "main", remote]);
  git("init", "-q", "-b", "main"); git("config", "user.name", "Ada Stone"); git("config", "user.email", "ada@example.com");
  git("remote", "add", "origin", remote);
  put("README.md", "# Columns\n"); put("src/app.ts", "export const n = 1;\n"); put("old.txt", "old\n");
  git("add", "-A"); git("commit", "-qm", "Start the column notes");
  // a history longer than one page, the newest three not pushed yet
  for (let i = 1; i <= 60; i++) {
    put("log.txt", `${"step\n".repeat(i)}`);
    git("add", "-A"); git("commit", "-qm", `Note step ${i}`, "-m", i === 60 ? "Counts the last step." : "");
    if (i === 57) git("push", "-q", "-u", "origin", "main");
  }
  git("branch", "docs"); git("branch", "feature/login");
  // two staged files, three not staged: a change, a new file and a deletion
  put("src/app.ts", "export const n = 2;\nexport const m = 3;\n"); put("README.md", "# Columns\n\nHexagonal.\n");
  git("add", "src/app.ts", "README.md");
  put("greet.txt", "Hi world\n"); put("notes.md", "draft\n"); fs.rmSync(path.join(work, "old.txt"));
  const total = Number(git("rev-list", "--count", "HEAD").trim());
  const C = "#view .chatv", P = "#p-changes";
  const q = (s) => JSON.stringify(s);
  const count = (sel) => js(`document.querySelectorAll(${q(sel)}).length`);
  const sections = () => js(`[...document.querySelectorAll("${P} .gsec")].map((s) => s.querySelector("b").textContent + " " + s.querySelector("span").textContent)`);
  const idle = () => until(`!document.querySelector("${P} [data-commit]")?.textContent.includes("Committing")`, "the panel idle");
  const dialog = (title) => until(`document.querySelector(".dlg #dlg-t")?.textContent === ${q(title)}`, `the dialog "${title}"`);

  await require("./onb.cjs").pairBox(h);
  await require("./onb.cjs").nav(h, "chat");
  await until(`document.querySelector("${C} .pick [data-start]")`, "Start in the chat", 30000);
  await click(`${C} .pick [data-start]`);
  await until(`document.querySelector("#machine .hs.ready")`, "the engine ready", 90000);
  await until(`document.querySelector("${C} .pick [data-pickf-other]")`, "the folder picker", 20000);
  await click(`${C} [data-pickf-other]`);
  await until(`document.querySelector("${C} .fold[aria-current=true]")`, "the folder picked", 20000);

  // Staged and Changes, with counts and letters; the commit box takes what is staged
  await click('[data-p="changes"]');
  await until(`document.querySelectorAll("${P} .gsec").length === 2`, "Staged and Changes", 20000);
  const secs = await sections();
  if (secs.join() !== "Staged 2,Changes 3") throw new Error(`the sections are wrong: ${secs}`);
  const letters = await js(`[...document.querySelectorAll("${P} [data-cf]")].map((b) => b.dataset.cf + "=" + b.querySelector(".gl").textContent).join()`);
  for (const want of ["s:src/app.ts=M", "s:README.md=M", "u:greet.txt=M", "u:notes.md=U", "u:old.txt=D"]) if (!letters.includes(want)) throw new Error(`no ${want} in ${letters}`);
  if (await js(`document.querySelector("${P} .gbr b").textContent !== "main" || !document.querySelector("${P} .gsync")?.textContent.includes("↑3")`)) throw new Error("the header does not say main, 3 ahead");
  await until(`document.querySelector("${P} [data-msg]")?.value.length > 0`, "the drafted commit message", 20000);
  if (await js(`document.querySelector("${P} [data-commit]").textContent !== "Commit 2 staged"`)) throw new Error("the button does not say Commit 2 staged");
  await click(`${P} [data-cf="u:greet.txt"]`);
  await until(`[...document.querySelectorAll("${P} .cf.open [data-cf]")].some((b) => b.dataset.cf === "u:greet.txt") && document.querySelector("${P} .cf.open .diff .a")`, "greet.txt's diff");
  await hover(`${P} [data-cf="u:greet.txt"]`);
  await shot("changes");
  await shot("commit-staged", `${P} .pfoot`, 8);
  await shot("diff", P, 0);

  // stage and unstage one file
  await click(`${P} [data-gst="greet.txt"]`);
  await until(`document.querySelectorAll("${P} .gsec")[0]?.textContent.startsWith("Staged3")`, "greet.txt staged");
  if (!git("diff", "--cached", "--name-only").includes("greet.txt")) throw new Error("greet.txt is not staged in git");
  await click(`${P} [data-gun="greet.txt"]`);
  await until(`document.querySelectorAll("${P} .gsec")[0]?.textContent.startsWith("Staged2")`, "greet.txt unstaged");
  if (git("diff", "--cached", "--name-only").includes("greet.txt")) throw new Error("greet.txt is still staged in git");

  // discard asks in the one dialog: No keeps the file, Discard puts it back
  await click(`${P} [data-gdis="greet.txt"]`);
  await dialog("Discard changes to greet.txt?");
  if (await js(`!document.querySelector(".dlg [data-dyes]").classList.contains("danger")`)) throw new Error("discard is not the destructive button");
  await shot("discard-confirm");
  await click(".dlg [data-dno]");
  await wait(300);
  if (read("greet.txt") !== "Hi world\n") throw new Error("Cancel discarded the change");
  await click(`${P} [data-gdis="greet.txt"]`);
  await dialog("Discard changes to greet.txt?");
  await click(".dlg [data-dyes]");
  await until(`!document.querySelector('${P} [data-cf="u:greet.txt"]')`, "greet.txt discarded");
  if (read("greet.txt") !== "Hello world\n") throw new Error("greet.txt did not go back");
  // a file new to git is deleted
  await click(`${P} [data-gdis="notes.md"]`);
  await dialog("Delete notes.md?");
  await click(".dlg [data-dyes]");
  await until(`!document.querySelector('${P} [data-cf="u:notes.md"]')`, "notes.md deleted");
  if (fs.existsSync(path.join(work, "notes.md"))) throw new Error("notes.md is still there");

  // stage all, unstage all: nothing staged makes the button Commit all
  await click(`${P} [data-gstall]`);
  await until(`document.querySelectorAll("${P} .gsec").length === 1 && document.querySelector("${P} .gsec b").textContent === "Staged"`, "everything staged");
  if (git("diff", "--name-only").trim()) throw new Error("Stage all left changes unstaged");
  await click(`${P} [data-gunall]`);
  await until(`document.querySelectorAll("${P} .gsec").length === 1 && document.querySelector("${P} .gsec b").textContent === "Changes"`, "everything unstaged");
  if (git("diff", "--cached", "--name-only").trim()) throw new Error("Unstage all left changes staged");
  await until(`document.querySelector("${P} [data-commit]")?.textContent === "Commit all"`, "Commit all");
  await until(`document.querySelector("${P} [data-msg]")?.value.length > 0`, "the message drafted again", 20000);
  await shot("commit-all", `${P} .pfoot`, 8);

  // commit what is staged, and only that
  await click(`${P} [data-gst="src/app.ts"]`);
  await until(`document.querySelector("${P} [data-commit]")?.textContent === "Commit 1 staged"`, "Commit 1 staged");
  await js(`(() => { const t = document.querySelector("${P} [data-msg]"); t.value = "Count to three"; t.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(`${P} [data-commit]`);
  await until(`![...document.querySelectorAll("${P} [data-cf]")].some((b) => b.dataset.cf.endsWith("src/app.ts"))`, "the staged commit", 20000);
  await idle();
  if (git("show", "--name-only", "--format=%s", "HEAD").trim() !== "Count to three\n\nsrc/app.ts") throw new Error(`the commit took more than what was staged: ${git("show", "--name-only", "--format=%s", "HEAD")}`);
  if (!git("status", "--porcelain").includes(" D old.txt")) throw new Error("the unstaged deletion went into the commit");

  // the branch menu: switch with a change carried along (asked first), then a new branch through the dialog
  await click(`${P} [data-gmenu="branch"]`);
  await until(`document.querySelectorAll(".ctx.gpop [data-gsw]").length >= 3`, "the branch menu");
  if (await js(`!document.querySelector('.ctx.gpop [data-gsw="main"][aria-current] .ic') || !document.querySelector('.ctx.gpop [data-gsw="feature/login"]')`)) throw new Error("the branch menu does not tick main or lacks a branch");
  await shot("branch-menu");
  await click('.ctx.gpop [data-gsw="docs"]');
  await dialog("Switch to docs?");
  await click(".dlg [data-dyes]");
  await until(`document.querySelector("${P} .gbr b")?.textContent === "docs"`, "on docs");
  if (git("rev-parse", "--abbrev-ref", "HEAD").trim() !== "docs" || !git("status", "--porcelain").includes(" D old.txt")) throw new Error("the switch lost the change or the branch");
  await click(`${P} [data-gmenu="branch"]`);
  await until(`document.querySelector(".ctx.gpop [data-gnew]")`, "New branch");
  await click(".ctx.gpop [data-gnew]");
  await dialog("New branch");
  await js(`(() => { const i = document.querySelector(".dlg input[name=name]"); i.value = "topic/columns"; i.dispatchEvent(new Event("input", { bubbles: true })); })()`);
  await click(".dlg [data-dyes]");
  await until(`document.querySelector("${P} .gbr b")?.textContent === "topic/columns"`, "on the new branch");
  if (git("rev-parse", "--abbrev-ref", "HEAD").trim() !== "topic/columns") throw new Error("the new branch is not current in git");
  await click(`${P} [data-gmenu="branch"]`);
  await until(`document.querySelector('.ctx.gpop [data-gsw="main"]')`, "main in the menu");
  await click('.ctx.gpop [data-gsw="main"]');
  await dialog("Switch to main?");
  await click(".dlg [data-dyes]");
  await until(`document.querySelector("${P} .gbr b")?.textContent === "main"`, "back on main");

  // the "…" menu: fetch from the remote
  await click(`${P} [data-gmenu="more"]`);
  await until(`document.querySelector(".ctx.gpop [data-gfetch]")`, "the more menu");
  await shot("more-menu");
  await click(".ctx.gpop [data-gfetch]");
  await until(`document.querySelector("#toast")?.textContent.includes("Fetched")`, "Fetched");

  // the history a page at a time
  await click(`${P} [data-gview]`);
  await until(`document.querySelectorAll("${P} .gc").length === 50 && document.querySelector("${P} [data-gmore]")`, "the first page of the history", 20000);
  const first = await js(`document.querySelector("${P} .gc .gs").textContent + "|" + document.querySelector("${P} .gc .gm").textContent`);
  if (!first.startsWith("Count to three|") || !first.includes("Ada Stone") || !first.includes("Not pushed")) throw new Error(`the newest commit reads ${first}`);
  await shot("history");
  await click(`${P} [data-gmore]`);
  await until(`document.querySelectorAll("${P} .gc").length === ${total + 1} && !document.querySelector("${P} [data-gmore]")`, "the whole history after Older commits", 20000);
  await js(`document.querySelector("${P} .pbody").scrollTop = 0`);
  // a commit's files, then a file's diff in it
  await js(`document.querySelectorAll("${P} .gct")[1].click()`);
  await until(`document.querySelector("${P} .gc.open [data-cf]")`, "the commit's files", 20000);
  await click(`${P} .gc.open [data-cf]`);
  await until(`document.querySelector("${P} .gc.open .diff .a")`, "the commit's diff");
  if (await js(`document.querySelector("${P} .gc.open .gbody")?.textContent !== "Counts the last step."`)) throw new Error("the commit's body is missing");
  await shot("commit-detail");

  // undo the last commit: it is not pushed, so it comes off and its change is staged again
  await js(`document.querySelectorAll("${P} .gct")[0].click()`);
  await until(`document.querySelector("${P} .gc.open [data-gundo]")`, "Undo commit on the newest commit", 20000);
  await click(`${P} .gc.open [data-gundo]`);
  await dialog("Undo this commit?");
  await click(".dlg [data-dyes]");
  await until(`document.querySelector('${P} [data-cf="s:src/app.ts"]')`, "the undone change staged", 20000);
  if (Number(git("rev-list", "--count", "HEAD").trim()) !== total) throw new Error("the commit is still on the branch");

  // discard all asks once for every unstaged change
  await click(`${P} [data-gdisall]`);
  await dialog("Discard 2 changes?");
  await click(".dlg [data-dyes]");
  await until(`!document.querySelector('${P} [data-cf^="u:"]')`, "every unstaged change discarded");
  if (!fs.existsSync(path.join(work, "old.txt")) || read("README.md") !== "# Columns\n") throw new Error("old.txt or README.md did not go back");
  if (git("diff", "--cached", "--name-only").trim() !== "src/app.ts") throw new Error("Discard all touched the staged change");
  console.log(`git panel walked on ${total + 1} commits`);
};
