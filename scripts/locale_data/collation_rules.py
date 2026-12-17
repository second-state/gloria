"""The collation builder: the CLDR root collation and the rules of a tailoring (UTS 35, part 5).

The input is `FractionalUCA_SHORT.txt` and the rule text of `common/collation/*.xml`. The result is a list of
mappings: a code point with its context, and its collation elements. `collation.py` writes the mappings as tables.

The algorithm for the rules is the algorithm of the `CollationBuilder` of ICU: each root weight that a rule uses has
a list of nodes, a relation puts a node into a list, and the nodes get their weights after the last rule.

A collation element (CE) is (primary, secondary, tertiary).
- primary, 32 bits: the rank of the root weight in the high 16 bits. The low 16 bits are for the weights that a
  tailoring puts after a root weight, and for the code points of the implicit weights.
- secondary, 16 bits: a code of 9 bits for the root weight, and 7 bits for a tailoring.
- tertiary, 16 bits: 2 bits for the case, 6 bits for the root weight, and 8 bits for a tailoring.
A value that is 0 has no weight at its level.
"""

import bisect
import os
import re

PRIMARY, SECONDARY, TERTIARY, QUATERNARY, IDENTICAL = 0, 1, 2, 3, 4

# The codes of the secondary weights. A primary CE has the codes 1 to 15. A secondary CE has codes above 16:
# an accent is always larger than the difference of a letter (UTS 10, well-formedness condition 2).
BEFORE_CODE, COMMON_CODE, BOUNDARY_CODE = 1, 2, 16
SUB2 = 7
COMMON2 = COMMON_CODE << SUB2
BEFORE2 = BEFORE_CODE << SUB2
BOUNDARY2 = BOUNDARY_CODE << SUB2
COMMON3 = 5 << 8
BEFORE3 = 1 << 8
BOUNDARY3 = 0x3B << 8
CASE_MASK = 0xC000
UPPER = 0x8000

# The scripts of `[reorder ...]`, with the sample character of the script in the root data.
SAMPLES = {
    "space": 0xA0, "punct": 0x201C, "symbol": 0x263A, "currency": 0x20AC, "digit": 0x34, "Latn": 0x4C, "Grek": 0x3A9,
    "Cyrl": 0x42F, "Geor": 0x10D3, "Armn": 0x531, "Hebr": 0x5D0, "Arab": 0x628, "Ethi": 0x12A0, "Deva": 0x905,
    "Beng": 0x995, "Guru": 0xA15, "Gujr": 0xA95, "Orya": 0xB15, "Taml": 0xB95, "Telu": 0xC15, "Knda": 0xC95,
    "Mlym": 0xD15, "Sinh": 0xD85, "Thai": 0xE17, "Mong": 0x1826, "Hang": 0xAC00, "Kana": 0x304B, "Bopo": 0x3105,
    "Hani": 0x5B57,
}
CORE_GROUPS = ["space", "punct", "symbol", "currency", "digit"]


class Unicode:
    """The canonical decomposition, from UnicodeData.txt."""

    def __init__(self, path):
        self.ccc = {}
        self.decomposition = {}
        with open(path, encoding="ascii") as f:
            for line in f:
                parts = line.split(";")
                cp = int(parts[0], 16)
                if parts[3] != "0":
                    self.ccc[cp] = int(parts[3])
                if parts[5] and not parts[5].startswith("<"):
                    self.decomposition[cp] = [int(c, 16) for c in parts[5].split()]

    def _expand(self, cp, out):
        if 0xAC00 <= cp < 0xD7A4:
            s = cp - 0xAC00
            out += [0x1100 + s // 588, 0x1161 + s % 588 // 28]
            if s % 28:
                out.append(0x11A7 + s % 28)
        elif cp in self.decomposition:
            for c in self.decomposition[cp]:
                self._expand(c, out)
        else:
            out.append(cp)

    def nfd(self, cps):
        out = []
        for cp in cps:
            self._expand(cp, out)
        i = 0
        while i < len(out):
            j = i
            while j < len(out) and self.ccc.get(out[j], 0):
                j += 1
            out[i:j] = sorted(out[i:j], key=lambda c: self.ccc[c])
            i = j + 1
        return tuple(out)


class Root:
    """The CLDR root collation."""

    def __init__(self, directory, unicode):
        self.unicode = unicode
        raw = {}
        self.han = []

        def weights(ce):
            # `[U+4E03]`, `[U+4E03, 10]` (tertiary), and `[U+4E03, 70, 05]` have the primary weight of an ideograph.
            parts = [w.strip() for w in ce.split(",")]
            if parts[0].startswith("U+"):
                return parts[0], parts[1] if len(parts) > 2 else "05", parts[-1] if len(parts) > 1 else "05"
            return tuple(parts)

        with open(os.path.join(directory, "FractionalUCA_SHORT.txt"), encoding="utf-8") as f:
            for line in f:
                if line.startswith("[UCA version"):
                    self.version = line.split("=")[1].strip(" ]\n")
                if line.startswith("[Unified_Ideograph"):
                    for part in line.strip("[]\n").split()[1:]:
                        first, _, last = part.partition("..")
                        self.han.append((int(first, 16), int(last or first, 16)))
                if line.startswith("[last variable"):
                    last_variable = line.split("[")[2].split(",")[0].strip()
                m = re.match(r"([0-9A-F |]+);\s*(\[[^#]*)", line)
                if not m:
                    continue
                prefix, _, text = m[1].rpartition("|")
                key = (tuple(int(c, 16) for c in prefix.split()), tuple(int(c, 16) for c in text.split()))
                raw[key] = [weights(ce) for ce in re.findall(r"\[([^\]]*)\]", m[2])]
        # U+FDD0 starts contractions for the index of a list of names. No text has them.
        raw = {k: v for k, v in raw.items() if k[1][0] != 0xFDD0}

        def order(weight):
            return bytes.fromhex(weight.replace(" ", ""))

        primaries = sorted({ce[0] for ces in raw.values() for ce in ces if ce[0] and not ce[0].startswith("U+")}, key=order)
        seconds = {True: set(), False: set()}
        for ces in raw.values():
            for p, s, _ in ces:
                if s and s != "05":
                    seconds[bool(p)].add(s)
        second = {}
        for primary, first in ((True, COMMON_CODE + 1), (False, BOUNDARY_CODE + 1)):
            for i, s in enumerate(sorted(seconds[primary], key=order)):
                second[primary, s] = first + i
        second[True, "05"] = COMMON_CODE
        assert max(v for (p, _), v in second.items() if p) < BOUNDARY_CODE and all(s > "05" for p, s in second if p and s != "05")
        assert max(second.values()) < 1 << (16 - SUB2)

        # The ranks: the primaries of the file, then Han, then the code points without data, then the trailing primaries.
        rank = {}
        n = 0
        for p in primaries:
            if order(p)[0] >= 0xE0 and "han" not in rank:
                rank["han"] = n + 1
                rank["unassigned"] = n + 1 + len(self._han_blocks())
                n = rank["unassigned"] + 16
            if 0xE0 <= order(p)[0] < 0xE5:
                # The first primary of the unassigned code points.
                rank[p] = rank["unassigned"]
                continue
            n += 1
            rank[p] = n
        self.han_rank = rank["han"]
        self.unassigned_rank = rank["unassigned"]
        self.variable_top = rank[last_variable]
        self.first_trailing = n - len([p for p in primaries if order(p)[0] >= 0xE5]) + 1
        self.last_rank = n

        self.map = {}
        self.contexts = {}
        self.boundaries = {}
        for (prefix, text), ces in raw.items():
            assert fast_path_knows(prefix, text) or text[0] == 0xFDD1
            out = tuple(
                (self.implicit(int(p[2:], 16))[0][0] if p.startswith("U+") else rank[p] << 16 if p else 0, second[bool(p), s] << SUB2 if s else 0, int(t, 16) << 8 if t else 0) for p, s, t in ces
            )
            if text[0] == 0xFDD1:
                self.boundaries[text[1]] = out[0][0]
            if len(text) == 1 and not prefix:
                self.map[text[0]] = out
            else:
                self.contexts.setdefault(text[0], {})[prefix, text[1:]] = out
        self.map.setdefault(0xFDD1, self.implicit(0xFDD1))
        # The weights of the root, for the weights before and after a root weight.
        self.primaries = sorted({r << 16 for r in rank.values()})
        self.seconds = {}
        self.thirds = {}
        for ces in list(self.map.values()) + [c for d in self.contexts.values() for c in d.values()]:
            for p, s, t in ces:
                self.seconds.setdefault(p, set()).add(s)
                self.thirds.setdefault((p, s), set()).add(t & 0x3FFF)

    def _han_blocks(self):
        """One rank holds 65536 ideographs."""
        return range(0, sum(b - a + 1 for a, b in self.han), 0x10000)

    def implicit(self, cp):
        """The CE of a code point without data (UTS 10, section 10.1.3): Han in the order of the blocks, then the others."""
        index = 0
        for first, last in self.han:
            if first <= cp <= last:
                p = (self.han_rank << 16) + index + cp - first
                return ((p, COMMON2, COMMON3),)
            index += last - first + 1
        return (((self.unassigned_rank << 16) + cp, COMMON2, COMMON3),)

    def lookup(self, cp):
        return self.map.get(cp) or (() if cp in self.map else self.implicit(cp)), self.contexts.get(cp)

    def primary_before(self, p):
        if self.han_rank <= p >> 16 < self.unassigned_rank and p > self.han_rank << 16:
            return p - 1
        return self.primaries[bisect.bisect_left(self.primaries, p) - 1]

    def primary_after(self, p):
        return self.primaries[bisect.bisect_right(self.primaries, p)]

    def second_before(self, p, s):
        below = [x for x in self.seconds.get(p, ()) if x < s]
        return max(below) if below else (0 if p == 0 else BEFORE2)

    def second_after(self, p, s):
        above = [x for x in self.seconds.get(p, ()) if x > s]
        return min(above) if above else (BOUNDARY2 if p else 0x10000)

    def third_after(self, p, s, t):
        above = [x for x in self.thirds.get((p, s), ()) if x > t]
        return min(above) if above else (BOUNDARY3 if s else 0x4000)

    def third_before(self, p, s, t):
        below = [x for x in self.thirds.get((p, s), ()) if x < t]
        return max(below) if below else (0 if s == 0 else BEFORE3)


def elements(lookup, ccc, cps):
    """The CEs of a text in NFD: the algorithm of UTS 10, section 7.2, with prefixes (UTS 35, part 5, section 3.12)."""
    cps = list(cps)
    out = []
    i = 0
    while i < len(cps):
        ces, contexts = lookup(cps[i])
        if contexts:
            best = -1
            for prefix, _ in contexts:
                if len(prefix) > best and tuple(cps[max(0, i - len(prefix)):i]) == prefix:
                    best = len(prefix)
            found = {suffix: c for (prefix, suffix), c in contexts.items() if len(prefix) == best} if best >= 0 else {}
            ces = found.get((), ces)
            match = ()
            for suffix in found:
                if len(suffix) > len(match) and tuple(cps[i + 1:i + 1 + len(suffix)]) == suffix:
                    match = suffix
            ces = found.get(match, ces)
            end = i + 1 + len(match)
            # Discontiguous contractions: a mark that no other mark blocks.
            j = end
            last = 0
            while j < len(cps) and ccc.get(cps[j], 0):
                if ccc[cps[j]] > last and match + (cps[j],) in found:
                    match += (cps[j],)
                    ces = found[match]
                    del cps[j]
                else:
                    last = ccc[cps[j]]
                    j += 1
            i = end - 1
        out += ces
        i += 1
    return out


class Node:
    __slots__ = ("weight", "strength", "tailored", "before2", "before3", "prev", "next", "ce")

    def __init__(self, weight, strength, tailored=False):
        self.weight, self.strength, self.tailored = weight, strength, tailored
        self.before2 = self.before3 = False
        self.prev = self.next = None
        self.ce = None


class Temp:
    """A CE whose weights are not known before the last rule."""

    __slots__ = ("node", "strength", "case")

    def __init__(self, node, strength, case=0):
        self.node, self.strength, self.case = node, strength, case


def strength_of(ce):
    if isinstance(ce, Temp):
        return ce.strength
    p, s, t = ce
    return PRIMARY if p else SECONDARY if s else TERTIARY if t else IDENTICAL


ESCAPE = re.compile(r"\\u([0-9A-Fa-f]{4})|\\U([0-9A-Fa-f]{8})|\\(.)", re.S)


def unescape(text):
    return ESCAPE.sub(lambda m: m[3] or chr(int(m[1] or m[2], 16)), text)


def parse_set(text):
    """A set of characters: characters and ranges."""
    text = re.sub(r"\s", "", unescape(text.strip()[1:-1]))
    out = set()
    i = 0
    while i < len(text):
        first = last = ord(text[i])
        if text[i + 1:i + 2] == "-":
            last = ord(text[i + 2])
            i += 2
        out.update(range(first, last + 1))
        i += 1
    return out


class Tailoring:
    """The rules of one collation type of one locale."""

    def __init__(self, root, load):
        self.root = root
        # `load(locale, type)` gives the rule text for `[import ...]`.
        self.load = load
        self.primary_nodes = {}
        # The code points that the rules changed: (CEs, contexts).
        self.map = {}
        self.case_first = None
        self.backwards = False
        self.shifted = False
        self.reorder = []

    # ---- The parser ----

    def rules(self, text):
        i = 0
        chain = None
        while True:
            i = self.skip(text, i)
            if i >= len(text):
                return
            c = text[i]
            if c == "[":
                end = self.bracket(text, i)
                self.setting(text[i + 1:end - 1])
                i = end
            elif c == "&":
                i, chain = self.reset(text, i + 1)
            elif c in "<=":
                i, chain = self.relation(text, i, chain)
            else:
                raise ValueError(f"a rule has the character {c!r} at {text[i:i + 40]!r}")

    @staticmethod
    def skip(text, i):
        while i < len(text):
            if text[i] == "#":
                while i < len(text) and text[i] not in "\n\r":
                    i += 1
            elif text[i] in " \t\r\n‎‏﻿":
                i += 1
            else:
                break
        return i

    @staticmethod
    def bracket(text, i):
        depth = 0
        while True:
            if text[i] == "\\":
                i += 1
            elif text[i] == "[":
                depth += 1
            elif text[i] == "]":
                depth -= 1
                if depth == 0:
                    return i + 1
            i += 1

    def string(self, text, i):
        """A string of a rule. It ends at white space or at a syntax character. The result has (code point, quoted)."""
        i = self.skip(text, i)
        out = []
        while i < len(text):
            c = text[i]
            if c == "'":
                if text[i + 1:i + 2] == "'":
                    out.append((0x27, True))
                    i += 2
                    continue
                i += 1
                while text[i] != "'" or text[i + 1:i + 2] == "'":
                    if text[i] == "'":
                        i += 1
                    m = ESCAPE.match(text, i)
                    out.append((ord(m[3]) if m and m[3] else int(m[1] or m[2], 16) if m else ord(text[i]), True))
                    i = m.end() if m else i + 1
                i += 1
            elif c == "\\":
                m = ESCAPE.match(text, i)
                out.append((ord(m[3]) if m[3] else int(m[1] or m[2], 16), True))
                i = m.end()
            elif c in " \t\r\n‎‏" or (c < "\x7f" and not c.isalnum() and c != "-") or (c == "-" and not out):
                break
            else:
                out.append((ord(c), False))
                i += 1
        if not out:
            raise ValueError(f"a rule has no string at {text[i:i + 40]!r}")
        return i, out

    def reset(self, text, i):
        i = self.skip(text, i)
        before = IDENTICAL
        m = re.compile(r"\[\s*before\s+([123])\s*\]").match(text, i)
        if m:
            before = int(m[1]) - 1
            i = self.skip(text, m.end())
        if text[i] == "[":
            end = self.bracket(text, i)
            ces = [self.special(" ".join(text[i + 1:end - 1].split()))]
            i = end
        else:
            i, s = self.string(text, i)
            ces = self.elements(self.root.unicode.nfd([c for c, _ in s]))
        if before != IDENTICAL:
            self.reset_before(ces, before)
        return i, ces

    def relation(self, text, i, ces):
        if text[i] == "=":
            strength = IDENTICAL
            i += 1
        else:
            n = 0
            while text[i] == "<":
                n += 1
                i += 1
            strength = n - 1
        if text[i] == "*":
            i, chars = self.string(text, i + 1)
            k = 0
            while k < len(chars):
                first = last = chars[k][0]
                if k + 2 < len(chars) and chars[k + 1] == (0x2D, False):
                    last = chars[k + 2][0]
                    k += 2
                for c in range(first, last + 1):
                    self.relate(strength, ces, [], [c], [])
                k += 1
            return i, ces
        i, s = self.string(text, i)
        prefix, extension = [], []
        i = self.skip(text, i)
        if text[i:i + 1] == "|":
            prefix = s
            i, s = self.string(text, i + 1)
            i = self.skip(text, i)
        if text[i:i + 1] == "/":
            i, extension = self.string(text, i + 1)
        self.relate(strength, ces, [c for c, _ in prefix], [c for c, _ in s], [c for c, _ in extension])
        return i, ces

    def setting(self, text):
        name, _, value = text.strip().partition(" ")
        value = value.strip()
        if name == "import":
            self.rules(self.load(value))
        elif name == "reorder":
            self.reorder = value.split()
        elif name == "caseFirst":
            self.case_first = {"upper": "upper", "lower": "lower", "off": "false"}[value]
        elif name == "backwards" and value == "2":
            self.backwards = True
        elif name == "alternate":
            self.shifted = value == "shifted"
        elif name == "suppressContractions":
            for cp in parse_set(value):
                ces, contexts = self.lookup(cp)
                if contexts:
                    # The data without a context stays.
                    self.map[cp] = (contexts.get(((), ()), ces), None)
        elif (name, value) in (("normalization", "on"), ("strength", "3")) or name == "optimize":
            # The engine always has the normalization, and ECMA-402 gives the strength.
            pass
        else:
            raise ValueError(f"the setting [{text}] is not known")

    # ---- The graph ----

    def lookup(self, cp):
        if cp in self.map:
            return self.map[cp]
        return self.root.lookup(cp)

    def elements(self, cps):
        return elements(self.lookup, self.root.unicode.ccc, cps)

    @staticmethod
    def insert(prev, node):
        node.prev, node.next = prev, prev.next
        if prev.next:
            prev.next.prev = node
        prev.next = node
        return node

    def primary_node(self, p):
        if p not in self.primary_nodes:
            self.primary_nodes[p] = Node(p, PRIMARY)
        return self.primary_nodes[p]

    @staticmethod
    def common_node(node, strength):
        if node.strength >= strength or not (node.before2 if strength == SECONDARY else node.before3):
            return node
        common = COMMON2 if strength == SECONDARY else COMMON3
        node = node.next
        while True:
            node = node.next
            if not (node.tailored or node.strength > strength or node.weight < common):
                return node

    def weak_node(self, node, weight, level):
        common = COMMON2 if level == SECONDARY else COMMON3
        if weight == common:
            return self.common_node(node, level)
        if 0 < weight < common and not (node.before2 if level == SECONDARY else node.before3):
            # The first weight below the common weight: the common weight gets a node of its own.
            explicit = Node(common, level)
            if level == SECONDARY:
                explicit.before3, node.before3 = node.before3, False
                node.before2 = True
            else:
                node.before3 = True
            below = self.insert(node, Node(weight, level))
            self.insert(below, explicit)
            return below
        at = node
        while at.next:
            n = at.next
            if n.strength < level:
                break
            if n.strength == level and not n.tailored:
                if n.weight == weight:
                    return n
                if n.weight > weight:
                    break
            at = n
        return self.insert(at, Node(weight, level))

    def root_node(self, ce, strength):
        p, s, t = ce
        node = self.primary_node(p)
        if strength >= SECONDARY:
            node = self.weak_node(node, s, SECONDARY)
            if strength >= TERTIARY:
                node = self.weak_node(node, t & 0x3FFF, TERTIARY)
        return node

    def node_for(self, ces, strength):
        while ces and strength_of(ces[-1]) > strength:
            ces.pop()
        if not ces:
            ces.append((0, 0, 0))
        ce = ces[-1]
        return ce.node if isinstance(ce, Temp) else self.root_node(ce, strength)

    def weight_before(self, node, level):
        """The root weight before the weight of a node."""
        t = node.weight if node.strength == TERTIARY else COMMON3
        while node.strength > SECONDARY:
            node = node.prev
        before = BEFORE2 if level == SECONDARY else BEFORE3
        if node.tailored:
            return before
        s = node.weight if node.strength == SECONDARY else COMMON2
        while node.strength > PRIMARY:
            node = node.prev
        if node.tailored:
            return before
        if level == SECONDARY:
            return self.root.second_before(node.weight, s)
        return self.root.third_before(node.weight, s, t)

    def reset_before(self, ces, strength):
        node = self.node_for(ces, strength)
        while node.strength > strength:
            node = node.prev
        if node.strength == strength and node.tailored:
            node = node.prev
        elif strength == PRIMARY:
            node = self.primary_node(self.root.primary_before(node.weight))
            while node.next:
                node = node.next
        else:
            node = self.common_node(node, SECONDARY)
            if strength >= TERTIARY:
                node = self.common_node(node, TERTIARY)
            if node.strength == strength:
                weight = self.weight_before(node, strength)
                prev = node.prev
                n = prev
                while True:
                    if n.strength < strength:
                        previous = COMMON2 if strength == SECONDARY else COMMON3
                        break
                    if n.strength == strength and not n.tailored:
                        previous = n.weight
                        break
                    n = n.prev
                node = prev if previous == weight else self.insert(prev, Node(weight, strength))
            else:
                node = self.weak_node(node, self.weight_before(node, strength), strength)
            strength = strength_of(ces[-1])
        ces[-1] = Temp(node, strength)

    def special(self, name):
        """The CE of a position such as `[last regular]`."""
        r = self.root
        boundary = False
        strength = PRIMARY
        if name in ("first tertiary ignorable", "last tertiary ignorable"):
            return (0, 0, 0)
        if name in ("first secondary ignorable", "first primary ignorable"):
            strength = TERTIARY if "secondary" in name else SECONDARY
            node = self.root_node((0, 0, 0), strength)
            if node.next and node.next.tailored and node.next.strength == strength:
                return Temp(node.next, strength)
            assert strength == SECONDARY
            s = min(x for x in r.seconds[0] if x)
            ce = (0, s, COMMON3)
        elif name == "last secondary ignorable":
            # The root has no tertiary CE: the position is the gap before the first.
            strength = TERTIARY
            ce = (0, 0, 0)
        elif name == "last primary ignorable":
            strength = SECONDARY
            ce = (0, max(r.seconds[0]), COMMON3)
        elif name == "first variable":
            ce, boundary = (r.boundaries[0xA0], COMMON2, COMMON3), True
        elif name == "last variable":
            p = r.variable_top << 16
            s = max(r.seconds[p])
            ce = (p, s, max(r.thirds[p, s]))
        elif name == "first regular":
            ce, boundary = (r.boundaries[0x263A], COMMON2, COMMON3), True
        elif name == "last regular":
            ce = (r.boundaries[0x5B57], COMMON2, COMMON3)
        elif name == "first implicit":
            ce = r.implicit(0x4E00)[0]
        elif name == "first trailing":
            ce, boundary = (r.first_trailing << 16, COMMON2, COMMON3), True
        else:
            raise ValueError(f"the position [{name}] is not known")
        node = self.root_node(ce, strength)
        if name.startswith("first"):
            if not (node.before2 or node.before3) and boundary:
                if node.next:
                    node = node.next
                    ce = Temp(node, strength)
                else:
                    ce = (r.primary_after(node.weight), COMMON2, COMMON3)
                    node = self.root_node(ce, PRIMARY)
            if node.before2 or node.before3:
                if node.before2:
                    node = node.next.next
                if node.before3:
                    node = node.next.next
                ce = Temp(node, strength)
        else:
            while node.next and node.next.strength >= strength:
                node = node.next
            if node.tailored:
                ce = Temp(node, strength)
        return ce

    def relate(self, strength, ces, prefix, text, extension):
        """Put `text` after the last position. `ces` has the CEs of the position, and then the CEs of `text`."""
        nfd = self.root.unicode.nfd
        prefix, text = nfd(prefix), nfd(text)
        if strength != IDENTICAL:
            at = self.node_for(ces, strength)
            ce = ces[-1]
            if strength >= SECONDARY:
                at = self.common_node(at, SECONDARY)
                if strength >= TERTIARY:
                    at = self.common_node(at, TERTIARY)
            while at.next and at.next.strength > strength:
                at = at.next
            node = self.insert(at, Node(0, strength, True))
            ces[-1] = Temp(node, min(strength, strength_of(ce)))
        self.set_case(ces, text)
        out = ces + (self.elements(nfd(extension)) if extension else [])
        if text[0] == 0xFDD0:
            return
        old = self.elements(prefix + text)[len(self.elements(prefix)):] if prefix else self.elements(text)
        if same(old, out):
            return
        assert fast_path_knows(prefix, text)
        base, contexts = self.lookup(text[0])
        if prefix or len(text) > 1 or contexts:
            contexts = dict(contexts or {})
            contexts.setdefault(((), ()), tuple(base))
            contexts[prefix, text[1:]] = tuple(out)
            # A prefix without a contraction after it has the data of the character alone.
            contexts.setdefault((prefix, ()), contexts[(), ()])
            self.map[text[0]] = (contexts[(), ()], contexts)
        else:
            self.map[text[0]] = (tuple(out), None)

    def set_case(self, ces, text):
        """The case of the CEs comes from the root CEs of the text."""
        count = sum(strength_of(c) == PRIMARY for c in ces)
        cases = []
        if count:
            base = [t >> 14 for p, _, t in elements(self.root.lookup, self.root.unicode.ccc, text) if p]
            cases = base[:count]
            if len(base) > count and any(c != cases[-1] for c in base[count:]):
                cases[-1] = 1
        for i, ce in enumerate(ces):
            strength = strength_of(ce)
            case = 0
            if strength == PRIMARY:
                case = cases.pop(0) if cases else 0
            elif strength == TERTIARY:
                case = 2
            if isinstance(ce, Temp):
                ces[i] = Temp(ce.node, ce.strength, case << 14)
            else:
                ces[i] = (ce[0], ce[1], ce[2] & 0x3FFF | case << 14)

    # ---- The weights ----

    def finish(self):
        for first, node in self.primary_nodes.items():
            p = first
            s = 0 if p == 0 else COMMON2
            t = 0 if p == 0 else COMMON3
            limit = self.root.primary_after(p) if p else None
            while node:
                if node.tailored:
                    if node.strength == PRIMARY:
                        assert p, "a primary weight after an ignorable"
                        p, s, t = p + 1, COMMON2, COMMON3
                        assert p < limit and not self.root.han_rank <= p >> 16 < self.root.unassigned_rank
                    elif node.strength == SECONDARY:
                        if not s & ((1 << SUB2) - 1):
                            end2 = self.root.second_after(p, s)
                        s, t = (s or BOUNDARY2) + 1, COMMON3
                        assert s < end2, "there are too many secondary weights"
                    elif node.strength == TERTIARY:
                        if not t & 0xFF:
                            end3 = self.root.third_after(p, s, t)
                        t = (t or BOUNDARY3) + 1
                        assert t < end3, "there are too many tertiary weights"
                elif node.strength == SECONDARY:
                    s, t = node.weight, COMMON3 if node.weight else 0
                elif node.strength == TERTIARY:
                    t = node.weight
                node.ce = (p, s, t)
                node = node.next

        def final(ces):
            return tuple((*ce.node.ce[:2], ce.node.ce[2] | ce.case) if isinstance(ce, Temp) else ce for ce in ces if ce != (0, 0, 0))

        self.map = {
            cp: (final(ces), {k: final(v) for k, v in contexts.items()} if contexts else None) for cp, (ces, contexts) in self.map.items()
        }

    def reorder_table(self):
        """The order of the scripts: pairs (the last rank of a part, the distance that the part moves)."""
        if not self.reorder:
            return []
        r = self.root
        starts = sorted(set(r.boundaries.values()))
        end = r.unassigned_rank
        starts = [p >> 16 for p in starts if p >> 16 < end]
        groups = {a: b - 1 for a, b in zip(starts, starts[1:] + [end])}
        code = {name: r.boundaries[cp] >> 16 for name, cp in SAMPLES.items()}
        listed = [code[name] for name in self.reorder if name != "others"]
        core = [code[name] for name in CORE_GROUPS if code[name] not in listed]
        others = [g for g in starts if g not in listed and g not in core]
        at = self.reorder.index("others") if "others" in self.reorder else len(listed)
        new = core + listed[:at] + others + listed[at:]
        moved = {}
        rank = starts[0]
        for g in new:
            moved[g] = rank - g
            rank += groups[g] - g + 1
        out = [(starts[0] - 1, 0)]
        for g in starts:
            if out[-1][1] == moved[g]:
                out[-1] = (groups[g], moved[g])
            else:
                out.append((groups[g], moved[g]))
        if out[-1][1] == 0:
            out.pop()
        return out


def fast_path_knows(prefix, text):
    """The fast path of the engine (`Order::fast_weights`) expects an ideograph only in a context that an ideograph starts."""

    def han(c):
        return 0x4E00 <= c < 0xA000

    return han(text[0]) and not prefix or not any(map(han, prefix + text[1:]))


def same(a, b):
    def key(ce):
        return (id(ce.node), ce.strength, ce.case) if isinstance(ce, Temp) else ce

    return [key(x) for x in a if x != (0, 0, 0)] == [key(x) for x in b if x != (0, 0, 0)]
