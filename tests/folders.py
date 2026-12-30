#!/usr/bin/env python3
"""Checks that umodm knows each game of `folders.toml` by its folder: it takes
every copy listed for its own game, and refuses it for every other, naming the
program it lacks.

    python3 tests/folders.py [UMODM]

UMODM is the program to run, `umodm` on PATH when absent. Everything lies in a
temporary folder.
"""

import json
import os
import subprocess
import sys
import tempfile
import tomllib
from pathlib import Path

INDEX = Path(__file__).resolve().parent.parent
UMODM = sys.argv[1] if len(sys.argv) > 1 else "umodm"


def toml(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8"))


def lay(folder: Path, files: list[str]) -> Path:
    for file in files:
        path = folder / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
    return folder


def main() -> int:
    listed = toml(INDEX / "tests/folders.toml")
    copies = [c for c in listed["copy"] if c.get("on", sys.platform) == sys.platform]
    games = {
        game: toml(INDEX / f"packages/{game}/games/{game}.toml")
        for game in sorted({copy["game"] for copy in copies})
    }
    problems = []
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp).resolve()
        home = lay(base / "home", ["empty"])
        env = os.environ | {
            "UMODM_DATA_DIR": str(base / "data"),
            "HOME": str(home),
            "USERPROFILE": str(home),
        }

        def umodm(*args: str) -> dict:
            run = subprocess.run(
                [UMODM, "--json", *args], env=env, capture_output=True, text=True, encoding="utf-8"
            )
            lines = run.stdout.splitlines()
            if not lines:
                sys.exit(f"umodm {' '.join(args)}: {run.stderr}")
            return json.loads(lines[-1])

        def add(name: str, game: str, folder: Path) -> dict:
            """Adds `folder` as a copy of `game`, its other folders elsewhere."""
            roots = list(games[game]["roots"])
            primary = next(root for root in ("game", "instance") if root in roots)
            places = [f"{root}={folder if root == primary else home}" for root in roots]
            args = [arg for place in places for arg in ("--root", place)]
            reply = umodm("installation", "add", name, "-g", game, *args, "--build", "1")
            if "installation" in reply:
                return {"taken": Path(reply["installation"]["roots"][primary])}
            return {"refused": reply["error"].get("reason", json.dumps(reply["error"]))}

        umodm("package", "dev", "on")
        for game in games:
            umodm("package", "local", "add", str(INDEX / "packages" / game))

        for index, copy in enumerate(copies):
            what = f"{copy['game']}, {copy['what']}"
            folder = lay(base / f"copy {index}", copy["files"])
            given = folder / copy.get("given", ".")
            answer = add(f"copy {index}", copy["game"], given)
            wanted = folder / copy.get("taken", ".")
            if not answer.get("taken") or not answer["taken"].samefile(wanted):
                problems.append(f"{what}: {answer}, not {wanted}")

        others = [(copy["game"], copy) for copy in copies]
        others += [(None, wrong) for wrong in listed["wrong"]]
        for index, (own, copy) in enumerate(others):
            folder = lay(base / f"other {index}", copy["files"]) / copy.get("given", ".")
            for game, file in games.items():
                if game == own:
                    continue
                head = file["game"]
                message = f"is not the folder of {head['title']}: it has no {head['exe']}"
                refused = add(f"other {index} {game}", game, folder).get("refused", "")
                if message not in refused:
                    problems.append(f"{copy['what']} given for {game}: {refused or 'taken'}")

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    print(f"{len(games)} games, {len(copies)} folders of theirs, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
