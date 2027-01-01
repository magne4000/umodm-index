#!/usr/bin/env python3
"""Checks that an undo leaves each game of `loaders.toml` as it was before its
loader: umodm installs a made-up loader and a mod, the loader writes what it
writes as it runs, and once undone nothing of it is left but the player's.

    python3 tests/loaders.py [UMODM]

UMODM is the program to run, `umodm` on PATH when absent. Everything lies in a
temporary folder, and nothing is downloaded.
"""

import json
import sys
import tempfile
from pathlib import Path

from app import INDEX, App, build, each, game_file, lay, toml


# The headers of a 32-bit program for Windows, and nothing else.
PROGRAM = b"MZ".ljust(60, b"\0") + b"\x40\0\0\0" + b"PE\0\0" + bytes(20)


def tree(folder: Path) -> set[str]:
    paths = folder.rglob("*")
    return {path.relative_to(folder).as_posix() + "/" * path.is_dir() for path in paths}


def left(app: App, base: Path, loader: dict) -> tuple[set[str], set[str]]:
    """What the game's folder has after the undo that it had not before, and
    what it lacks."""
    game = loader["game"]
    folder = lay(base / "steamapps/common/game", loader["has"])
    if branch := loader.get("branch"):
        app_id = game_file(game)["stores"]["steam"]
        (base / f"steamapps/appmanifest_{app_id}.acf").write_text(
            f'"AppState" {{ "appid" "{app_id}" "installdir" "game" "buildid" "1" '
            f'"MountedConfig" {{ "BetaKey" "{branch}" }} }}',
            encoding="utf-8",
        )
    for program in loader.get("programs", []):
        (folder / program).write_bytes(PROGRAM)
    before = tree(folder)
    for file, text in loader.get("settings", {}).items():
        (app.home / file).write_text(text, encoding="utf-8")
    build = loader.get("build", "1")
    app.do("game", "add", game, "--id", "main", *app.roots(game, folder), "--build", build)
    for hook, files in loader["hooks"].items():
        artifact = lay(base / hook, files)
        for file, text in loader.get("holds", {}).items():
            (artifact / file).write_text(text, encoding="utf-8")
        app.do("library", "add", "-g", game, "--loader", hook, str(artifact))
    contract = base / "mod.toml"
    contract.write_text(
        'schema = 1\nid = "m"\nname = "M"\n'
        f'files = [{{ file = "a", to = {json.dumps(loader["mod"])} }}]\n'
        f"depends = {json.dumps(loader.get('asks', []))}\n"
    )
    mod = lay(base / "mod", ["a"])
    app.do("library", "add", "-g", game, "--contract", str(contract), str(mod))
    app.do("profile", "create", "-g", game, "p")
    if engine := loader.get("engine"):
        app.do("profile", "play-with", "-g", game, "-p", "p", engine)
    app.do("mod", "enable", "-g", game, "-p", "p", "m")
    app.do("profile", "use", "-g", "main", "p")

    def apply(*plan: str) -> None:
        review = app.do(*plan)["review"]
        risks = [risk.replace("_", "-") for risk in review.get("confirm", [])]
        confirm = [arg for risk in risks for arg in ("--confirm", risk)]
        app.do("apply", "main", "--plan", review["plan_id"], *confirm)

    apply("plan", "main")
    lay(folder, loader["wrote"] + loader.get("keeps", []))
    for file in loader.get("rewrote", []):
        with (folder / file).open("a", encoding="utf-8") as settings:
            settings.write("\nmore = 1\n")
    apply("undo", "main", "1", "--dry-run")
    after = tree(folder)
    kept = {part for file in loader.get("keeps", []) for part in above(file)}
    return after - before - kept, (before | kept) - after


def above(file: str) -> list[str]:
    """`file`, and each folder it lies in."""
    parts = file.split("/")
    return [file] + ["/".join(parts[:depth]) + "/" for depth in range(1, len(parts))]


def main() -> int:
    loaders = toml(INDEX / "tests/loaders.toml")["loader"]
    problems = []
    tried = {(loader["game"], hook) for loader in loaders for hook in loader["hooks"]}
    for package in sorted((INDEX / "packages").iterdir()):
        for hook in game_file(package.name).get("hook", []):
            # umodm installs none that another replaced: its own tests take one away.
            installed = "replaced_by" not in hook
            if installed and "writes" in hook and (package.name, hook["id"]) not in tried:
                problems.append(f"{package.name}: what {hook['id']} writes is in no test")
    here = [loader for loader in loaders if loader.get("on", sys.platform) == sys.platform]
    build(loader["game"] for loader in here)

    def undone(loader: dict) -> tuple[set[str], set[str]]:
        with tempfile.TemporaryDirectory() as temp:
            base = Path(temp).resolve()
            return left(App(base, [loader["game"]]), base, loader)

    for loader, (more, less) in zip(here, each(undone, here)):
        what = f"{loader['game']}, {' and '.join(loader['hooks'])}"
        if more:
            problems.append(f"{what}: the undo left {', '.join(sorted(more))}")
        if less:
            problems.append(f"{what}: the undo took {', '.join(sorted(less))}")

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    print(f"{len(loaders)} loaders, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
