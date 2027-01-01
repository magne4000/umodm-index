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

from app import INDEX, App, build, each, game_file, lay, toml


def main() -> int:
    listed = toml(INDEX / "tests/folders.toml")
    copies = [c for c in listed["copy"] if c.get("on", sys.platform) == sys.platform]
    games = {game: game_file(game) for game in sorted({copy["game"] for copy in copies})}
    build(games)
    with tempfile.TemporaryDirectory() as temp:
        base = Path(temp).resolve()
        # A umodm for each game: whether it takes a folder depends on no other.
        apps = dict(zip(games, each(lambda game: App(base / "apps" / game, [game]), games)))

        def add(name: str, game: str, folder: Path) -> dict:
            app = apps[game]
            roots = app.roots(game, folder)
            reply = app.call("game", "add", game, "--id", name, *roots, "--build", "1")
            if "installation" in reply:
                added = reply["installation"]
                primary = "instance" if "instance" in added["roots"] else "game"
                return {"taken": Path(added["roots"][primary]), "side": added["side"]}
            return {"refused": reply["error"]}

        def own(at: int) -> str | None:
            """What is wrong with how its game takes the copy `at`."""
            copy = copies[at]
            what = f"{copy['game']}, {copy['what']}"
            folder = lay(base / f"copy {at}", copy["files"])
            answer = add(f"copy {at}", copy["game"], folder / copy.get("given", "."))
            wanted = folder / copy.get("taken", ".")
            if not answer.get("taken") or not answer["taken"].samefile(wanted):
                return f"{what}: {answer}, not {wanted}"
            if (answer["side"] == "server") != copy.get("server", False):
                return f"{what}: taken as {answer['side']}"
            return None

        def other(question: tuple[str, str, Path]) -> str | None:
            """What is wrong with how a game refuses the copy of another."""
            what, game, folder = question
            head = games[game]["game"]
            refused = add(folder.name, game, folder).get("refused", {})
            said = (refused.get("error"), refused.get("game"))
            # Of two games whose programs have one name, a file beside it tells.
            tells = {head["exe"], *head.get("exe_beside", []), *head.get("exe_not_beside", [])}
            named = tells & {*refused.get("programs", []), refused.get("others")}
            if said != ("wrong_folder", head["title"]) or not named:
                return f"{what} given for {game}: {refused or 'taken'}"
            return None

        others = []
        for index, copy in enumerate(copies + listed["wrong"]):
            folder = lay(base / f"other {index}", copy["files"]) / copy.get("given", ".")
            others += [(copy["what"], game, folder) for game in games if game != copy.get("game")]
        problems = [it for it in each(own, range(len(copies))) + each(other, others) if it]

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    print(f"{len(games)} games, {len(copies)} folders of theirs, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
