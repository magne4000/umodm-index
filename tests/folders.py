#!/usr/bin/env python3
"""Checks that umodm knows each game of `folders.toml` by its folder: it takes
every copy listed for its own game, tells the game's dedicated server from the
game, and refuses it for every other, naming the program it lacks.

    python3 tests/folders.py [UMODM]

UMODM is the program to run, `umodm` on PATH when absent. Everything lies in a
temporary folder.
"""

import sys
import tempfile
from pathlib import Path

from app import INDEX, App, game_file, lay, toml


def main() -> int:
    listed = toml(INDEX / "tests/folders.toml")
    copies = [c for c in listed["copy"] if c.get("on", sys.platform) == sys.platform]
    games = {game: game_file(game) for game in sorted({copy["game"] for copy in copies})}
    problems = []
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp).resolve()
        app = App(base, list(games))

        def add(name: str, game: str, folder: Path) -> dict:
            roots = app.roots(game, folder)
            reply = app.call("installation", "add", name, "-g", game, *roots, "--build", "1")
            if "installation" in reply:
                added = reply["installation"]
                primary = "instance" if "instance" in added["roots"] else "game"
                return {"taken": Path(added["roots"][primary]), "side": added["side"]}
            return {"refused": reply["error"]}

        for index, copy in enumerate(copies):
            what = f"{copy['game']}, {copy['what']}"
            folder = lay(base / f"copy {index}", copy["files"])
            given = folder / copy.get("given", ".")
            answer = add(f"copy {index}", copy["game"], given)
            wanted = folder / copy.get("taken", ".")
            if not answer.get("taken") or not answer["taken"].samefile(wanted):
                problems.append(f"{what}: {answer}, not {wanted}")
            elif (answer["side"] == "server") != copy.get("server", False):
                problems.append(f"{what}: taken as {answer['side']}")

        others = [(copy["game"], copy) for copy in copies]
        others += [(None, wrong) for wrong in listed["wrong"]]
        for index, (own, copy) in enumerate(others):
            folder = lay(base / f"other {index}", copy["files"]) / copy.get("given", ".")
            for game, file in games.items():
                if game == own:
                    continue
                head = file["game"]
                refused = add(f"other {index} {game}", game, folder).get("refused", {})
                said = (refused.get("error"), refused.get("game"))
                # Of two games whose programs have one name, a file beside it tells.
                tells = {head["exe"], *head.get("exe_beside", []), *head.get("exe_not_beside", [])}
                named = tells & {*refused.get("programs", []), refused.get("others")}
                if said != ("wrong_folder", head["title"]) or not named:
                    problems.append(f"{copy['what']} given for {game}: {refused or 'taken'}")

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    print(f"{len(games)} games, {len(copies)} folders of theirs, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
