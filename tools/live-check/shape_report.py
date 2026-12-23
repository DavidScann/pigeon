#!/usr/bin/env python3
"""A readable form of the shape table that a `shape-recorder` build writes (shape.tsv).

The file holds procedure names, positions, fixed words and counts. Any cell outside that
vocabulary makes the whole file refused, without repeating the cell, so that a value of an
answer can never slip through this report.
"""
import argparse
import re
import sys
from pathlib import Path

HEADING = "messengpui shape table v1"
UNREADABLE_NAME = "unreadable name"
SOURCES = ("list", "chat", "older media", "search", "presence", "other")
STAGES = ("page", "envelope", "payload", "record")
ERRORS = (
    "Json", "NotAnObject", "MissingStep", "InvalidEnvelope", "InvalidDeclarations", "MalformedStep",
    "UnexpectedObject", "UnsupportedOpcode", "OperandCount", "OperandType", "InvalidI64",
    "InvalidBlob", "I64Overflow", "InvalidCondition", "UnsetSlot", "InvalidProcedureName",
    "UndeclaredProcedure", "HiddenProcedureCall", "ResourceLimit", "TooLarge", "InvalidJson",
    "DuplicateField", "InvalidField", "TooManyDependencies", "RecordError",
)
SIZES = ("<=128", "<=1024", "<=16384", ">16384")
LENGTHS = ("<=8", "<=32", "<=128", ">128")
BELOW = "int below 2^31"
BIT_14 = "int below 2^31 with bit 14"
KINDS = (
    "absent", "false", "true", "double", "blob", "array", "map", "unknown", "string empty",
    *(f"string {what} {length}" for what in ("digits", "https", "other") for length in LENGTHS),
    "int 0", "int 1", "int 2", "int -1", "int small", "int date ms", "int date s", "int id",
    "int other", BELOW, BIT_14,
)
MAX_COUNT = 999_999_999
MAX_ENTRIES = 400
MAX_POSITIONS = 200
MAX_ARGUMENTS = 100_000

# Positions of thread rows that are in doubt: this app's, and the phone app's (research R47).
DOUBTFUL = {
    "deleteThenInsertThread": (
        ("mute expiry", 14, 15), ("disappearing timer", 25, 30), ("unread count", 89, 152),
        ("thread tags (pinned is bit 14)", None, 121),
    ),
    "updateOrInsertThread": (("mute expiry", 14, 15),),
}
PRESENCE = {
    "deleteThenInsertContactPresence": (
        ("contact", 0), ("status, 2 is active", 1), ("last active", 2), ("expiry", 3),
    ),
}


class Refused(ValueError):
    pass


def name_ok(name):
    return name == UNREADABLE_NAME or bool(
        re.fullmatch(r"[A-Za-z][A-Za-z0-9_]{0,79}", name) and not re.search(r"[0-9]{5}", name))


def number(cell, most):
    if not re.fullmatch(r"0|[1-9][0-9]{0,8}", cell) or int(cell) > most:
        raise Refused
    return int(cell)


def word(cell, words):
    if cell not in words:
        raise Refused
    return cell


def parse(text):
    """The table as dictionaries, or `Refused` naming only the line."""
    lines = text.split("\n")
    if len(lines) < 3 or lines[0] != HEADING or lines[-1] != "":
        raise Refused("not a shape table of this version")
    table = {"dropped": 0, "entries": {}, "unreadable": {}}
    seen_dropped = False
    for index, line in enumerate(lines[1:-1], 2):
        try:
            cells = line.split("\t")
            if cells[0] == "dropped" and len(cells) == 2 and not seen_dropped:
                seen_dropped = True
                table["dropped"] = number(cells[1], MAX_COUNT)
            elif cells[0] == "entry" and len(cells) == 6:
                _, source, name, arguments, known, calls = cells
                key = (word(source, SOURCES), name, number(arguments, MAX_ARGUMENTS))
                if not name_ok(name) or key in table["entries"] or len(table["entries"]) >= MAX_ENTRIES:
                    raise Refused
                table["entries"][key] = {
                    "known": word(known, ("known", "unknown")) == "known",
                    "calls": number(calls, MAX_COUNT), "positions": {}}
            elif cells[0] == "pos" and len(cells) == 7:
                _, source, name, arguments, position, kind, count = cells
                key = (word(source, SOURCES), name, number(arguments, MAX_ARGUMENTS))
                entry = table["entries"].get(key)
                if entry is None:
                    raise Refused
                position = number(position, min(MAX_POSITIONS, key[2]) - 1)
                kinds = entry["positions"].setdefault(position, {})
                if word(kind, KINDS) in kinds:
                    raise Refused
                kinds[kind] = number(count, entry["calls"])
            elif cells[0] == "unreadable" and len(cells) == 6:
                _, source, stage, error, size, count = cells
                key = (word(source, SOURCES), word(stage, STAGES), word(error, ERRORS), word(size, SIZES))
                if key in table["unreadable"]:
                    raise Refused
                table["unreadable"][key] = number(count, MAX_COUNT)
            else:
                raise Refused
        except Refused:
            raise Refused(f"line {index} is not of the known vocabulary") from None
    return table


def kinds_text(kinds):
    return ", ".join(f"{kind} x{kinds[kind]}" for kind in KINDS if kind in kinds) or "nothing"


def entry_lines(key, entry):
    source, name, arguments = key
    yield f"  {name} ({arguments} arguments, {source}, {entry['calls']} calls)"
    for position in sorted(entry["positions"]):
        yield f"    {position:3}: {kinds_text(entry['positions'][position])}"


def doubt_lines(table):
    for (source, name, arguments), entry in sorted(table["entries"].items()):
        rows = entry["calls"]
        where = f"{name} ({source}, {arguments} arguments, {rows} rows)"
        for label, ours, app in DOUBTFUL.get(name, ()):
            for whose, position in (("our", ours), ("the phone app's", app)):
                if position is None:
                    continue
                if position >= arguments:
                    yield f"  {where}: {whose} {label} position {position} is past the end of the row."
                elif position >= MAX_POSITIONS:
                    yield f"  {where}: {whose} {label} position {position} is not recorded."
                else:
                    kinds = entry["positions"].get(position, {})
                    yield f"  {where}: at {whose} {label} position {position} came {kinds_text(kinds)}."
        for label, position in PRESENCE.get(name, ()):
            yield f"  {where}: at the {label} position {position} came {kinds_text(entry['positions'].get(position, {}))}."
        if name in DOUBTFUL:
            for position, kinds in sorted(entry["positions"].items()):
                if BIT_14 in kinds:
                    yield f"  {where}: bit 14 was set at position {position} in {kinds[BIT_14]} of {rows} rows."


def report(table):
    unknown = sorted((k, e) for k, e in table["entries"].items() if not e["known"])
    known = sorted((k, e) for k, e in table["entries"].items() if e["known"])
    out = [f"Calls left out because the table was full: {table['dropped']}", "", "Unknown procedures"]
    for key, entry in unknown:
        out.extend(entry_lines(key, entry))
    out += ["", "Doubtful positions"]
    out.extend(doubt_lines(table))
    out += ["", "Unreadable answers"]
    for (source, stage, error, size), count in sorted(table["unreadable"].items()):
        out.append(f"  {source}: {stage} {error}, {size} bytes, x{count}")
    out += ["", "Known procedures"]
    for key, entry in known:
        out.extend(entry_lines(key, entry))
    return "\n".join(out) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("table", type=Path, help="shape.tsv")
    args = parser.parse_args()
    try:
        table = parse(args.table.read_bytes().decode("utf-8", "strict"))
    except (Refused, UnicodeDecodeError) as error:
        reason = error if isinstance(error, Refused) else "not text"
        sys.exit(f"Refused: {reason}")
    sys.stdout.write(report(table))


if __name__ == "__main__":
    main()
