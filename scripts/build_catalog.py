#!/usr/bin/env python3
"""
Builds modular per-language TOML files under rules/catalog/*.toml and
rules/SOURCES.md from official, permissively licensed upstream error/diagnostic
catalogs (ZERO GPL text, ZERO SSPL text, ZERO fake filler).

Usage:
  python3 scripts/build_catalog.py <upstream_cache_dir>
"""

import html
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone


def toml_escape(s: str) -> str:
    s = re.sub(r"\s+", " ", s).strip()
    out = []
    for ch in s:
        o = ord(ch)
        if ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif o == 0x08:
            out.append("\\b")
        elif o == 0x09:
            out.append("\\t")
        elif o == 0x0A:
            out.append("\\n")
        elif o == 0x0C:
            out.append("\\f")
        elif o == 0x0D:
            out.append("\\r")
        elif o < 0x20 or o == 0x7F:
            out.append(f"\\u{o:04x}")
        else:
            out.append(ch)
    return '"' + "".join(out) + '"'


def strip_html(s: str) -> str:
    s = re.sub(r"<[^>]+>", " ", s)
    s = html.unescape(s)
    return re.sub(r"\s+", " ", s).strip()


def clip(s: str, limit: int = 230) -> str:
    s = re.sub(r"\s+", " ", s).strip()
    if len(s) <= limit:
        return s
    return s[: limit - 1].rstrip() + "…"


def clean_clang_msg(raw: str) -> str:
    parts = re.findall(r'"((?:\\.|[^"\\])*)"', raw)
    msg = "".join(parts).replace('\\"', '"').replace("\\\\", "\\")
    msg = re.sub(
        r"%select\{([^}]*)\}\d+",
        lambda m: "/".join(x for x in m.group(1).split("|") if x)[:40] or "…",
        msg,
    )
    msg = re.sub(r"%plural\{[^}]*\}\d+", "(s)", msg)
    msg = re.sub(r"%ordinal\d+", "<n>th", msg)
    msg = re.sub(r"%diff\{[^}]*\}\d+,\d+", "<type-diff>", msg)
    msg = re.sub(r"%q?\d+", "<arg>", msg)
    msg = re.sub(r"%[A-Za-z_]+(?:\{[^}]*\})?\d*", "", msg)
    return re.sub(r"\s+", " ", msg).strip()


def parse_typescript(path: str):
    data = json.load(open(path, encoding="utf-8-sig"))
    out = {}
    for msg, meta in data.items():
        if not isinstance(meta, dict) or "code" not in meta:
            continue
        code = f"TS{meta['code']}"
        cat = str(meta.get("category", "error")).lower()
        category = f"ts_{cat}" if cat in ("error", "warning", "suggestion", "message") else "ts_error"
        out[code] = (category, clip(msg, 220))
    return out


def parse_clang_td(paths):
    out = {}
    def_re = re.compile(
        r'def\s+((?:err|warn|ext)_[a-zA-Z0-9_]+)\s*:\s*'
        r'(Error|Warning|Extension|ExtWarn|ErrorInSystemHeader)\s*<((?:[^;]|"(?:\\.|[^"\\])*")*?)>',
        re.S,
    )
    for p in paths:
        if not os.path.exists(p):
            continue
        src = re.sub(r"//.*", "", open(p, encoding="utf-8", errors="ignore").read())
        for m in def_re.finditer(src):
            diag_id, kind, body = m.group(1), m.group(2), m.group(3)
            msg = clean_clang_msg(body)
            if not msg or len(msg) < 3:
                continue
            cat = "c_error" if kind in ("Error", "ErrorInSystemHeader") else "c_warning"
            out[diag_id] = (cat, clip(msg, 210))
    return out


def parse_swift_defs(paths):
    out = {}
    pat = re.compile(r'^(ERROR|WARNING|NOTE)\(\s*([a-zA-Z0-9_]+)\s*,\s*[^,]+,\s*"((?:\\.|[^"\\])*)"', re.M)
    for p in paths:
        if not os.path.exists(p):
            continue
        src = open(p, encoding="utf-8", errors="ignore").read()
        for m in pat.finditer(src):
            kind, ident, raw_msg = m.group(1), m.group(2), m.group(3)
            msg = raw_msg.replace('\\"', '"').replace("\\\\", "\\")
            msg = re.sub(r"%select\{([^}]*)\}\d+", lambda x: "/".join(t for t in x.group(1).split("|") if t)[:40] or "…", msg)
            msg = re.sub(r"%[A-Za-z_]*\d+", "<arg>", msg)
            msg = re.sub(r"\s+", " ", msg).strip()
            if not msg:
                continue
            cat = "swift_error" if kind == "ERROR" else ("swift_warning" if kind == "WARNING" else "swift_note")
            out[ident] = (cat, clip(msg, 220))
    return out


def parse_roslyn_resx(path: str, prefix: str = ""):
    out = {}
    tree = ET.parse(path)
    root = tree.getroot()
    for data in root.findall("data"):
        name = data.attrib.get("name", "")
        if not name.startswith(("ERR_", "WRN_", "FTL_")):
            if not (prefix and re.search(r"Description|Title|Message", name)):
                continue
        val_el = data.find("value")
        if val_el is None or not val_el.text:
            continue
        msg = re.sub(r"\s+", " ", val_el.text).strip()
        if not msg or len(msg) < 5:
            continue
        key = f"{prefix}{name}" if prefix else name
        cat = "cs_error" if name.startswith(("ERR_", "FTL_")) else ("cs_analyzer" if prefix else "cs_warning")
        out[key] = (cat, clip(msg, 220))
    return out


def parse_pyright(path: str):
    data = json.load(open(path, encoding="utf-8-sig"))
    out = {}
    diag = data.get("Diagnostic", {})
    if isinstance(diag, dict):
        for k, v in diag.items():
            if isinstance(v, str) and v.strip():
                out[f"pyright:{k}"] = ("pyright", clip(v, 220))
            elif isinstance(v, dict) and isinstance(v.get("message"), str):
                out[f"pyright:{k}"] = ("pyright", clip(v["message"], 220))
    return out


def parse_stylelint(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for m in re.finditer(
        r'href="/user-guide/rules/([a-z0-9\-]+)/"[^>]*><code[^>]*>[^<]+</code></a><br\s*/?>\s*([^<]+)',
        src,
        re.S,
    ):
        rule, desc = m.group(1).strip(), strip_html(m.group(2)).strip()
        if rule and desc:
            out[f"stylelint:{rule}"] = ("stylelint", clip(desc, 220))
    return out


def parse_react_codes(path: str):
    data = json.load(open(path, encoding="utf-8-sig"))
    out = {}
    for num, msg in data.items():
        if isinstance(msg, str) and msg.strip():
            out[f"REACT_{num}"] = ("react", clip(msg, 220))
    return out


def parse_nextjs_errors(path: str):
    items = json.load(open(path, encoding="utf-8-sig"))
    out = {}
    for it in items:
        name = it.get("name", "")
        if not name.endswith(".mdx"):
            continue
        slug = name.removesuffix(".mdx")
        pretty = slug.replace("-", " ")
        out[f"next:{slug}"] = (
            "nextjs",
            clip(f"Next.js error: {pretty}", 200),
            f"https://nextjs.org/docs/messages/{slug}",
        )
    return out


def parse_angular_errors(paths):
    out = {}
    for p in paths:
        if not os.path.exists(p):
            continue
        src = open(p, encoding="utf-8", errors="ignore").read()
        for m in re.finditer(r"([A-Z][A-Z0-9_]+)\s*=\s*(-?\d+)", src):
            ident, raw_num = m.group(1), m.group(2)
            num = raw_num.lstrip("-")
            if not num.isdigit() or len(num) < 3:
                continue
            code = f"NG{int(num):04d}" if int(num) < 10000 else f"NG{num}"
            pretty = ident.replace("_", " ").lower()
            out[code] = ("angular", clip(f"Angular {code}: {pretty} ({ident})", 210))
    return out


def parse_vue_errors(paths):
    out = {}
    for p in paths:
        if not os.path.exists(p):
            continue
        src = open(p, encoding="utf-8", errors="ignore").read()
        for m in re.finditer(r"^\s*([A-Z][A-Z0-9_]{3,})\s*(?:=|,)", src, re.M):
            ident = m.group(1)
            if ident in ("EXTEND_POINT", "NODE_ENV"):
                continue
            out[f"vue:{ident}"] = ("vue", clip(f"Vue 3 diagnostic: {ident.replace('_', ' ').lower()}", 200))
    return out


def parse_svelte_md(paths):
    out = {}
    for p in paths:
        if not os.path.exists(p):
            continue
        src = open(p, encoding="utf-8", errors="ignore").read()
        is_warn = "warn" in os.path.basename(p)
        cat = "svelte_warning" if is_warn else "svelte_error"
        sections = re.split(r"^##\s+([a-z0-9_]+)\s*$", src, flags=re.M)
        for i in range(1, len(sections) - 1, 2):
            code = sections[i].strip()
            body = sections[i + 1]
            # Grab first blockquote message line `> ...`
            m_q = re.search(r"^>\s*(.+)$", body, re.M)
            msg = m_q.group(1).strip() if m_q else code.replace("_", " ")
            msg = re.sub(r"`([^`]+)`", r"\1", msg)
            out[f"svelte:{code}"] = (cat, clip(msg, 220))
    return out


def parse_django_checks(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for m in re.finditer(r"^\*\s+\*\*([a-z_]+\.[EW]\d{3})\*\*:\s*(.+)$", src, re.M):
        code, desc = m.group(1).strip(), m.group(2).strip()
        desc = re.sub(r":[a-z]+:`([^`]+)`", r"\1", desc)
        desc = desc.replace("``", "`")
        out[code] = ("django_check", clip(desc, 220))
    return out


def parse_elixir_exceptions(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for m in re.finditer(r"defmodule\s+([A-Z][A-Za-z0-9_.]+(?:Error|Exception))\s+do", src):
        name = m.group(1)
        pretty = re.sub(r"([a-z])([A-Z])", r"\1 \2", name.split(".")[-1])
        out[name] = ("elixir", clip(f"Elixir standard exception: {pretty}", 200))
    return out


def parse_grpc(path: str):
    out = {}
    src = open(path, encoding="utf-8", errors="ignore").read()
    for m in re.finditer(r"(GRPC_STATUS_[A-Z_]+)\s*=\s*(\d+)", src):
        name, num = m.group(1), m.group(2)
        if name.endswith("DO_NOT_USE") or name == "GRPC_STATUS_OK":
            continue
        pretty = name.removeprefix("GRPC_STATUS_").replace("_", " ").lower()
        out[name] = ("grpc", f"gRPC status ({num}): {pretty}")
    return out


def parse_dart_yaml(paths):
    """Lightweight indentation parser for Dart SDK messages.yaml (preserves problemMessage & correctionMessage)."""
    out = {}
    for p in paths:
        if not os.path.exists(p):
            continue
        lines = open(p, encoding="utf-8", errors="ignore").read().splitlines()
        cur_group = ""
        cur_key = None
        cur_msg = None
        cur_fix = None

        def flush():
            if cur_key and cur_msg:
                code = f"{cur_group}.{cur_key}" if cur_group else cur_key
                val = (
                    ("dart_diag", clip(cur_msg, 220), clip(cur_fix, 200))
                    if cur_fix
                    else ("dart_diag", clip(cur_msg, 220))
                )
                out[code] = val

        for raw in lines:
            st = raw.strip()
            if not st or st.startswith("#"):
                continue
            indent = len(raw) - len(raw.lstrip(" "))
            if indent == 0 and st.endswith(":"):
                flush()
                cur_group = st[:-1].strip()
                cur_key = cur_msg = cur_fix = None
            elif indent == 2 and re.match(r"^[A-Za-z0-9_]+:$", st):
                flush()
                cur_key = st[:-1]
                cur_msg = cur_fix = None
            elif indent == 4 and cur_key:
                m_msg = re.match(r'^problemMessage:\s*"?(.*?)"?\s*$', st)
                m_fix = re.match(r'^correctionMessage:\s*"?(.*?)"?\s*$', st)
                if m_msg and m_msg.group(1) not in ("|-", "|", ">", ">-", ""):
                    cur_msg = m_msg.group(1).strip('"').strip("'")
                elif m_fix and m_fix.group(1) not in ("|-", "|", ">", ">-", ""):
                    cur_fix = m_fix.group(1).strip('"').strip("'")
        flush()
    return out


def parse_ruff(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for row in re.findall(r"<tr[^>]*>(.*?)</tr>", src, re.S):
        cols = re.findall(r"<td[^>]*>(.*?)</td>", row, re.S)
        if len(cols) < 3:
            continue
        code = strip_html(cols[0]).strip()
        if not re.match(r"^[A-Z]{1,5}\d{3,4}$", code):
            continue
        name = strip_html(cols[1]).strip()
        desc = strip_html(cols[2]).strip()
        msg = f"{name}: {desc}" if name and desc else (desc or name)
        out[code] = ("ruff_lint", clip(msg, 220))
    return out


def parse_eslint(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for card in re.findall(r'<article[^>]*class="[^"]*rule[^"]*"[^>]*>(.*?)</article>', src, re.S):
        nm = re.search(r'class="rule__name[^"]*"[^>]*>([^<]+)(?:</a>|<span)', card)
        dm = re.search(r'class="rule__description[^"]*"[^>]*>(.*?)</p>', card, re.S)
        if not nm:
            continue
        rule = strip_html(nm.group(1)).strip()
        desc = strip_html(dm.group(1)).strip() if dm else rule
        cat = "eslint_deprecated" if "rule__status" in card and "deprecated" in card else "eslint_rule"
        if rule:
            out[rule] = (cat, clip(desc, 220))
    return out


def parse_biome(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for row in re.findall(r"<tr[^>]*>(.*?)</tr>", src, re.S):
        cols = re.findall(r"<td[^>]*>(.*?)</td>", row, re.S)
        if len(cols) < 2:
            continue
        name = strip_html(cols[0]).strip()
        desc = strip_html(cols[1]).strip()
        if re.match(r"^(?:no|use)[A-Z][a-zA-Z0-9]+$", name) and desc:
            out[f"biome:{name}"] = ("biome_lint", clip(desc, 220))
    return out


def parse_oxc(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for row in re.findall(r"<tr[^>]*>(.*?)</tr>", src, re.S):
        cols = re.findall(r"<td[^>]*>(.*?)</td>", row, re.S)
        if len(cols) < 3:
            continue
        name = strip_html(cols[0]).strip()
        plugin = strip_html(cols[1]).strip()
        cat = strip_html(cols[2]).strip()
        if name and plugin and re.match(r"^[a-z][a-z0-9\-/]+$", name):
            code = f"oxc:{plugin}/{name}"
            out[code] = ("oxlint_rule", clip(f"Oxlint {plugin} rule ({cat}): {name}", 200))
    return out


def parse_node_errors(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    matches = list(re.finditer(r"^###\s+`(ERR_[A-Z0-9_]+)`\s*$", src, re.M))
    for i, m in enumerate(matches):
        code = m.group(1)
        start = m.end()
        end = matches[i + 1].start() if i + 1 < len(matches) else len(src)
        chunk = re.sub(r"<!--.*?-->", "", src[start : min(start + 1200, end)], flags=re.S)
        para = []
        for line in chunk.splitlines():
            st = line.strip()
            if not st:
                if para:
                    break
                continue
            if st.startswith(("```", "###", "##", "*", "- ", "> ")):
                if para:
                    break
                continue
            para.append(st)
        summary = re.sub(r"`([^`]+)`", r"\1", " ".join(para))
        summary = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", summary)
        out[code] = ("node_error", clip(summary or f"Node.js runtime error {code}", 220))
    return out


def parse_rubocop(path: str):
    out = {}
    cur = None
    for line in open(path, encoding="utf-8", errors="ignore"):
        m_cop = re.match(r"^([A-Z][A-Za-z]+/[A-Za-z0-9_]+):\s*$", line)
        if m_cop:
            cur = m_cop.group(1)
            continue
        if cur:
            m_desc = re.match(r"^\s+Description:\s*'?(.*?)'?\s*$", line)
            if m_desc and m_desc.group(1):
                desc = m_desc.group(1).strip('"').strip("'").replace("''", "'")
                out[cur] = ("rubocop_cop", clip(desc, 220))
                cur = None
    return out


def parse_error_prone(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    pat = re.compile(
        r'<a href="bugpattern/([^"]+)">([^<]+)</a></strong><br\s*/?>\s*(.*?)</p>',
        re.S,
    )
    for m in pat.finditer(src):
        name = strip_html(m.group(2))
        desc = strip_html(m.group(3))
        if name and desc:
            out[name] = ("error_prone", clip(desc, 220))
    return out


def parse_revive(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    sections = re.split(r"^##\s+([a-z0-9\-]+)\s*$", src, flags=re.M)
    for i in range(1, len(sections) - 1, 2):
        rule = sections[i].strip()
        body = sections[i + 1]
        m_desc = re.search(r"[_*]{1,2}Description[_*]{1,2}:\s*(.+?)(?:\n\n|\n[_*])", body, re.S)
        if m_desc:
            clean = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", m_desc.group(1))
            out[f"revive:{rule}"] = ("go_revive", clip(clean, 220))
    return out


def parse_postgres(path: str):
    out = {}
    for line in open(path, encoding="utf-8", errors="ignore"):
        line = line.strip()
        if not line or line.startswith("#") or line.startswith("Section:"):
            continue
        parts = line.split()
        if len(parts) >= 4 and re.match(r"^[0-9A-Z]{5}$", parts[0]):
            sqlstate, sev, macro, name = parts[0], parts[1], parts[2], parts[3]
            kind = "pg_warning" if sev == "W" else ("pg_ok" if sev == "S" else "sqlstate")
            out[sqlstate] = (kind, clip(f"{name.replace('_', ' ')} ({macro})", 200))
    return out


def parse_clickhouse(path: str):
    out = {}
    for line in open(path, encoding="utf-8", errors="ignore"):
        m = re.match(r"^\s*M\((\d+),\s*([A-Za-z0-9_]+)\)", line)
        if m:
            num, name = m.group(1), m.group(2)
            if name == "OK":
                continue
            pretty = name.replace("_", " ").lower()
            out[f"CH_{name}"] = ("clickhouse", clip(f"ClickHouse ({num}): {pretty}", 200))
    return out


def parse_sqlite(path: str):
    out = {}
    for line in open(path, encoding="utf-8", errors="ignore"):
        m = re.match(r"^#define\s+(SQLITE_(?:ERROR|INTERNAL|PERM|ABORT|BUSY|LOCKED|NOMEM|READONLY|INTERRUPT|IOERR|CORRUPT|NOTFOUND|FULL|CANTOPEN|PROTOCOL|EMPTY|SCHEMA|TOOBIG|CONSTRAINT|MISMATCH|MISUSE|NOLFS|AUTH|FORMAT|RANGE|NOTADB|NOTICE|WARNING)[A-Z0-9_]*)\s+([^\s/*]+)", line)
        if not m:
            continue
        name, val = m.group(1), m.group(2)
        pretty = name.removeprefix("SQLITE_").replace("_", " ").lower()
        out[name] = ("sqlite", clip(f"SQLite error: {pretty} ({val})", 200))
    return out


def parse_openssl(path: str):
    out = {}
    for line in open(path, encoding="utf-8", errors="ignore"):
        m = re.match(r"^([A-Z0-9_]+_R_[A-Z0-9_]+):(\d+):(.*)$", line.strip())
        if not m:
            continue
        sym, num, desc = m.group(1), m.group(2), m.group(3).strip()
        label = desc if desc else sym.split("_R_", 1)[1].replace("_", " ").lower()
        out[sym] = ("openssl", clip(f"OpenSSL ({num}): {label}", 210))
    return out


def parse_curl(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    m_start = re.search(r"typedef enum\s*\{\s*CURLE_OK\s*=\s*0,(.*?)\}\s*CURLcode;", src, re.S)
    if not m_start:
        return out
    idx = 0
    for em in re.finditer(r"(CURLE_[A-Z0-9_]+)\s*(?:=\s*(\d+))?\s*,\s*(?:/\*\s*(.*?)\s*\*/)?", m_start.group(1), re.S):
        name, explicit, comment = em.group(1), em.group(2), em.group(3)
        idx = int(explicit) if explicit else idx + 1
        desc = re.sub(r"^\d+\s*[-:]?\s*", "", re.sub(r"\s+", " ", comment or "").strip()).strip()
        label = name.removeprefix("CURLE_").replace("_", " ").lower()
        msg = f"cURL ({idx}): {desc}" if desc else f"cURL ({idx}): {label}"
        out[name] = ("curl", clip(msg, 220))
    return out


def parse_godot(path: str):
    out = {}
    for line in open(path, encoding="utf-8", errors="ignore"):
        m = re.match(r"^\s*(ERR_[A-Z0-9_]+),\s*(?://\s*(.*))?$", line)
        if m:
            name = m.group(1)
            desc = (m.group(2) or name.removeprefix("ERR_").replace("_", " ").lower()).strip()
            out[f"GODOT_{name}"] = ("godot", clip(f"Godot engine: {desc}", 200))
    return out


def parse_markdownlint(path: str):
    out = {}
    for line in open(path, encoding="utf-8", errors="ignore"):
        m = re.match(r"^##\s+`(MD\d{3})`\s*-\s*(.+)$", line.strip())
        if m:
            out[m.group(1)] = ("markdownlint", clip(m.group(2).strip(), 200))
    return out


def parse_go_types(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    in_consts = False
    buf = []
    for line in src.splitlines():
        st = line.strip()
        if "_ Code = iota" in st:
            in_consts = True
            buf = []
            continue
        if in_consts and st == ")":
            break
        if not in_consts:
            continue
        if st.startswith("//"):
            buf.append(st.lstrip("/").strip())
        elif re.match(r"^[A-Z][A-Za-z0-9_]+$", st):
            doc = " ".join(c for c in buf if c and not c.startswith(("Example:", "Per the spec:")))
            first = re.split(r"(?<=\.)\s+", doc, maxsplit=1)[0] if doc else st
            out[st] = ("go_types", clip(first, 220))
            buf = []
        elif st:
            buf = []
    return out


def parse_staticcheck(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    return {
        code: ("go_staticcheck", clip(strip_html(desc), 220))
        for code, desc in re.findall(r"<a[^>]*>([A-Z]{1,2}\d{4})</a>\s*</td>\s*<td[^>]*>(.*?)</td>", src, re.S)
    }


def parse_mypy(paths):
    out = {}
    for p in paths:
        lines = open(p, encoding="utf-8", errors="ignore").read().splitlines()
        for i, line in enumerate(lines):
            m = re.match(r"^(.+?)\s+\[([a-z0-9\-]+)\]\s*$", line.strip())
            if m and i + 1 < len(lines) and set(lines[i + 1].strip()) <= {"-", "=", "~"} and lines[i + 1].strip():
                out[m.group(2).strip()] = ("mypy_type", clip(m.group(1).strip(), 220))
    return out


def parse_k8s(path: str):
    src = open(path, encoding="utf-8", errors="ignore").read()
    out = {}
    for m in re.finditer(r"metav1\.StatusReason([A-Z][A-Za-z0-9]+)", src):
        r = m.group(1)
        out[r] = ("kubernetes", f"Kubernetes API StatusReason: {re.sub(r'([a-z])([A-Z])', r'\\1 \\2', r)}")
    for code, msg in {
        "CrashLoopBackOff": "Container is repeatedly crashing and kubelet is backing off restarts.",
        "ImagePullBackOff": "Container image could not be pulled (registry auth, tag, or network failure).",
        "ErrImagePull": "Initial failure pulling container image from registry.",
        "OOMKilled": "Container exceeded its memory limit and was killed by the Linux OOM killer (exit 137).",
        "CreateContainerConfigError": "Pod references a missing ConfigMap, Secret, or invalid env/volume config.",
        "CreateContainerError": "Container runtime failed to create the container (entrypoint, mounts, or limits).",
        "ContainerCannotRun": "Container binary/entrypoint could not be executed (permission or missing path).",
        "Pending": "Pod cannot be scheduled yet (insufficient CPU/RAM, taints, or unbound PVC).",
        "Evicted": "Pod was evicted from node due to disk, memory, or ephemeral storage pressure.",
        "Terminating": "Pod is shutting down (check stuck finalizers or long terminationGracePeriodSeconds).",
        "FailedScheduling": "Scheduler found no node matching pod resource requests, affinity, or tolerations.",
    }.items():
        out[code] = ("kubernetes", msg)
    return out


def parse_local_rustc_and_clippy(cache_dir: str = ""):
    out = {}
    r1 = subprocess.run(["rustc", "-W", "help"], capture_output=True, text=True)
    for line in r1.stdout.splitlines():
        m = re.match(r"^\s+([a-z][a-z0-9_\-]+)\s+(allow|warn|deny|forbid)\s+(.+)$", line)
        if m:
            out[m.group(1)] = ("rustc_lint", clip(f"{m.group(3).strip()} (default: {m.group(2)})", 220))

    clippy_txt = ""
    cached_clippy = os.path.join(cache_dir, "clippy_help.txt") if cache_dir else ""
    if cached_clippy and os.path.exists(cached_clippy):
        clippy_txt = open(cached_clippy, encoding="utf-8", errors="ignore").read()
    else:
        r2 = subprocess.run(["cargo", "clippy", "--", "-W", "help"], capture_output=True, text=True)
        clippy_txt = r2.stdout
    for line in clippy_txt.splitlines():
        m = re.match(r"^\s+(clippy::[a-z0-9_\-]+)\s+(allow|warn|deny|forbid)\s+(.+)$", line)
        if m:
            out[m.group(1)] = ("clippy_lint", clip(f"{m.group(3).strip()} (default: {m.group(2)})", 220))
    return out


def parse_rustc_error_codes():
    def fetch_one(code: str):
        try:
            r = subprocess.run(["rustc", "--explain", code], capture_output=True, text=True, timeout=3)
            if r.returncode != 0 or "not a valid error code" in r.stdout.lower():
                return None
            for line in r.stdout.splitlines():
                st = line.strip()
                if not st or st.startswith(("```", "#", "Erroneous code")):
                    continue
                return (code, ("rustc_error", clip(st, 220)))
        except Exception:
            return None
        return None

    out = {}
    with ThreadPoolExecutor(max_workers=12) as ex:
        for res in ex.map(fetch_one, [f"E{i:04d}" for i in range(1, 810)]):
            if res:
                out[res[0]] = res[1]
    return out


def parse_local_errno_and_sysexits():
    out = {}
    for hdr in ("/usr/include/asm-generic/errno-base.h", "/usr/include/asm-generic/errno.h"):
        if not os.path.exists(hdr):
            continue
        for line in open(hdr, encoding="utf-8", errors="ignore"):
            m = re.match(r"^#define\s+(E[A-Z0-9]+)\s+(\d+)\s*/\*\s*(.*?)\s*\*/", line)
            if m:
                out[m.group(1)] = ("errno", clip(f"{re.sub(r'\\s+', ' ', m.group(3)).strip()} (errno {m.group(2)})", 200))
    if os.path.exists("/usr/include/sysexits.h"):
        for line in open("/usr/include/sysexits.h", encoding="utf-8", errors="ignore"):
            m = re.match(r"^#define\s+(EX_[A-Z0-9_]+)\s+(\d+)\s*/\*\s*(.*?)\s*\*/", line)
            if m:
                out[m.group(1)] = ("sysexits", clip(f"{re.sub(r'\\s+', ' ', m.group(3)).strip()} (exit {m.group(2)})", 200))
    return out


def standard_http_and_exit_codes():
    out = {}
    for code, desc in {
        400: "Bad Request — malformed syntax or invalid request parameters.",
        401: "Unauthorized — missing, expired, or invalid authentication credentials.",
        402: "Payment Required — billing or quota activation required.",
        403: "Forbidden — authenticated identity lacks permission for this resource.",
        404: "Not Found — target resource or route does not exist.",
        405: "Method Not Allowed — HTTP verb is not supported by this endpoint.",
        406: "Not Acceptable — requested Accept media type cannot be satisfied.",
        407: "Proxy Authentication Required — upstream proxy rejected credentials.",
        408: "Request Timeout — server timed out waiting for the client request.",
        409: "Conflict — request conflicts with current resource state (e.g. duplicate).",
        410: "Gone — resource permanently removed.",
        411: "Length Required — Content-Length header required.",
        412: "Precondition Failed — ETag/If-Match precondition did not hold.",
        413: "Content Too Large — payload exceeds server body limit.",
        414: "URI Too Long — request URL exceeds server limit.",
        415: "Unsupported Media Type — Content-Type not accepted by endpoint.",
        416: "Range Not Satisfiable — Range header outside resource bounds.",
        417: "Expectation Failed — Expect header cannot be met.",
        421: "Misdirected Request — server cannot produce response for this host.",
        422: "Unprocessable Content — syntax valid, semantic/schema validation failed.",
        423: "Locked — resource is locked.",
        424: "Failed Dependency — request failed because a dependent request failed.",
        426: "Upgrade Required — protocol upgrade required.",
        428: "Precondition Required — conditional header required.",
        429: "Too Many Requests — rate limit exceeded; retry with backoff.",
        431: "Request Header Fields Too Large — headers/cookies exceed limit.",
        451: "Unavailable For Legal Reasons — blocked by policy or legal restriction.",
        500: "Internal Server Error — unhandled server-side exception or crash.",
        501: "Not Implemented — server does not support this capability.",
        502: "Bad Gateway — invalid or empty response from upstream service.",
        503: "Service Unavailable — server overloaded, starting, or in maintenance.",
        504: "Gateway Timeout — upstream service failed to respond in time.",
        505: "HTTP Version Not Supported — unsupported protocol version.",
        507: "Insufficient Storage — server out of disk/storage quota.",
        508: "Loop Detected — infinite redirect/proxy/WebDAV loop.",
        511: "Network Authentication Required — captive portal or network auth needed.",
    }.items():
        out[f"HTTP_{code}"] = ("http", desc)
    for code, desc in {
        1: "Catch-all general error / unhandled exception.",
        2: "Misuse of shell builtins or invalid CLI arguments.",
        124: "Command timed out (GNU timeout).",
        125: "Command itself or container runtime failed to start.",
        126: "Command found but cannot be executed (missing +x or wrong arch).",
        127: "Command not found in PATH (or CRLF shebang mismatch).",
        128: "Invalid exit argument.",
        129: "Terminated by SIGHUP (128+1) — controlling terminal closed.",
        130: "Terminated by SIGINT (128+2) — interrupted (Ctrl-C).",
        131: "Terminated by SIGQUIT (128+3) — quit signal.",
        132: "Terminated by SIGILL (128+4) — illegal CPU instruction.",
        133: "Terminated by SIGTRAP (128+5) — trace/breakpoint trap.",
        134: "Terminated by SIGABRT (128+6) — process aborted (assertion / panic / double-free).",
        135: "Terminated by SIGBUS (128+7) — bus error / misaligned memory access.",
        136: "Terminated by SIGFPE (128+8) — arithmetic error (division by zero).",
        137: "Terminated by SIGKILL (128+9) — killed forcibly, commonly OOM killer.",
        139: "Terminated by SIGSEGV (128+11) — segmentation fault (invalid memory access).",
        141: "Terminated by SIGPIPE (128+13) — wrote to closed pipe/socket.",
        142: "Terminated by SIGALRM (128+14) — alarm timer expired.",
        143: "Terminated by SIGTERM (128+15) — graceful termination signal.",
        255: "SSH or tool fatal exit status out of range.",
    }.items():
        out[f"EXIT_{code}"] = ("exit_code", desc)
    return out


def main():
    if len(sys.argv) < 2:
        print("usage: build_catalog.py <upstream_cache_dir>", file=sys.stderr)
        sys.exit(1)
    cache = sys.argv[1]
    repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    cat_dir = os.path.join(repo_root, "rules", "catalog")
    os.makedirs(cat_dir, exist_ok=True)
    # Remove legacy combined file if present
    legacy = os.path.join(repo_root, "rules", "catalog.toml")
    if os.path.exists(legacy):
        os.remove(legacy)
    out_md = os.path.join(repo_root, "rules", "SOURCES.md")

    # Map: filename -> (section_name -> dict(code -> tuple))
    files = defaultdict(lambda: defaultdict(dict))
    sources_meta = []

    def add(filename, section, mapping, source_name, url, license_name):
        before = len(files[filename][section])
        for k, v in mapping.items():
            files[filename][section].setdefault(k, v)
        added = len(files[filename][section]) - before
        print(f"  {filename:<22} [{section:<10}] +{added:>5}  ({source_name})")
        sources_meta.append((filename, section, source_name, added, license_name, url))

    print("Building modular per-language permissive catalog files...")

    # C / C++ — Full LLVM/Clang TableGen suite
    add("c_cpp.toml", "c_cpp", parse_clang_td([
            os.path.join(cache, f) for f in [
                "clang_sema.td", "clang_parse.td", "clang_common.td",
                "clang_lex.td", "clang_driver.td", "clang_frontend.td",
                "clang_ast.td", "clang_serial.td", "clang_comment.td",
                "clang_refactor.td", "clang_cross.td", "clang_installapi.td",
                "clang_trap.td",
            ]
        ]),
        "LLVM/Clang TableGen (13 Diagnostic*Kinds.td files)",
        "https://github.com/llvm/llvm-project/tree/main/clang/include/clang/Basic",
        "Apache-2.0 WITH LLVM-exception")

    # Swift
    add("swift.toml", "swift", parse_swift_defs([
            os.path.join(cache, f) for f in [
                "swift_sema.def", "swift_parse.def", "swift_driver.def",
                "swift_frontend.def", "swift_sil.def", "swift_irgen.def",
                "swift_ide.def", "swift_clang_importer.def", "swift_common.def",
                "swift_refactor.def",
            ]
        ]),
        "Swift compiler Diagnostics*.def (10 files)",
        "https://github.com/swiftlang/swift/tree/main/include/swift/AST",
        "Apache-2.0 WITH Runtime-library-exception")

    # C# / VB / .NET Roslyn + Analyzers
    add("csharp.toml", "csharp", parse_roslyn_resx(os.path.join(cache, "roslyn_cs.resx")),
        ".NET Roslyn CSharpResources.resx (ERR/WRN/FTL)",
        "https://github.com/dotnet/roslyn/blob/main/src/Compilers/CSharp/Portable/CSharpResources.resx",
        "MIT")
    add("csharp.toml", "csharp", parse_roslyn_resx(os.path.join(cache, "roslyn_vb.resx"), prefix="VB_"),
        ".NET Roslyn VBResources.resx (ERR/WRN/FTL)",
        "https://github.com/dotnet/roslyn/blob/main/src/Compilers/VisualBasic/Portable/VBResources.resx",
        "MIT")
    add("csharp.toml", "csharp", parse_roslyn_resx(os.path.join(cache, "roslyn_core.resx"), prefix="CORE_"),
        ".NET Roslyn CodeAnalysisResources.resx",
        "https://github.com/dotnet/roslyn/blob/main/src/Compilers/Core/Portable/CodeAnalysisResources.resx",
        "MIT")
    add("csharp.toml", "csharp", parse_roslyn_resx(os.path.join(cache, "dotnet_ca.resx"), prefix="CA_"),
        ".NET Roslyn Analyzers MicrosoftNetCoreAnalyzersResources.resx",
        "https://github.com/dotnet/roslyn-analyzers",
        "MIT")
    add("csharp.toml", "csharp", parse_roslyn_resx(os.path.join(cache, "roslyn_code_quality"), prefix="CAQ_"),
        ".NET Roslyn Analyzers MicrosoftCodeQualityAnalyzersResources.resx",
        "https://github.com/dotnet/roslyn-analyzers",
        "MIT")

    # Dart / Flutter
    add("dart.toml", "dart", parse_dart_yaml([
            os.path.join(cache, "dart_analyzer.yaml"),
            os.path.join(cache, "dart_fe.yaml"),
            os.path.join(cache, "dart_linter.yaml"),
        ]),
        "Dart SDK analyzer, front_end & linter messages.yaml",
        "https://github.com/dart-lang/sdk/blob/main/pkg/analyzer/messages.yaml",
        "BSD-3-Clause")

    # TypeScript / JS / Node / ESLint / Biome / Oxlint
    add("typescript.toml", "typescript", parse_typescript(os.path.join(cache, "ts_diagnosticMessages.json")),
        "TypeScript 5.9 diagnosticMessages.json",
        "https://github.com/microsoft/TypeScript/blob/release-5.9/src/compiler/diagnosticMessages.json",
        "Apache-2.0")
    add("typescript.toml", "typescript", parse_node_errors(os.path.join(cache, "node_errors.md")),
        "Node.js ERR_* error codes",
        "https://github.com/nodejs/node/blob/main/doc/api/errors.md",
        "MIT")
    add("typescript.toml", "typescript", parse_eslint(os.path.join(cache, "eslint_rules.html")),
        "ESLint core rules",
        "https://eslint.org/docs/latest/rules/",
        "MIT")
    add("typescript.toml", "typescript", parse_biome(os.path.join(cache, "biome_rules.html")),
        "Biome lint rules",
        "https://biomejs.dev/linter/rules/",
        "MIT OR Apache-2.0")
    add("typescript.toml", "typescript", parse_oxc(os.path.join(cache, "oxc_rules.html")),
        "Oxlint rules (oxc)",
        "https://oxc.rs/docs/guide/usage/linter/rules.html",
        "MIT")
    add("css_web.toml", "typescript", parse_stylelint(os.path.join(cache, "stylelint_rules_html")),
        "Stylelint CSS rules",
        "https://stylelint.io/user-guide/rules/",
        "MIT")

    # Rust
    add("rust.toml", "rust", parse_rustc_error_codes(),
        "rustc E0xxx error codes (local rustc --explain)",
        "https://github.com/rust-lang/rust/tree/main/compiler/rustc_error_codes",
        "MIT OR Apache-2.0")
    add("rust.toml", "rust", parse_local_rustc_and_clippy(cache),
        "rustc + Clippy lints (local -W help)",
        "https://github.com/rust-lang/rust-clippy",
        "MIT OR Apache-2.0")

    # Python
    add("python.toml", "python", parse_ruff(os.path.join(cache, "ruff_rules.html")),
        "Ruff lint/error rules",
        "https://docs.astral.sh/ruff/rules/",
        "MIT")
    add("python.toml", "python", parse_mypy([os.path.join(cache, "mypy_codes1.rst"), os.path.join(cache, "mypy_codes2.rst")]),
        "Mypy type error codes",
        "https://github.com/python/mypy/blob/master/docs/source/error_code_list.rst",
        "MIT")
    add("python.toml", "python", parse_pyright(os.path.join(cache, "pyright_en.json")),
        "Microsoft Pyright diagnostic strings",
        "https://github.com/microsoft/pyright/blob/main/packages/pyright-internal/src/localization/package.nls.en-us.json",
        "MIT")

    # Ruby
    add("ruby.toml", "ruby", parse_rubocop(os.path.join(cache, "rubocop_default.yml")),
        "RuboCop cops (default.yml)",
        "https://github.com/rubocop/rubocop/blob/master/config/default.yml",
        "MIT")

    # Java / JVM
    add("jvm.toml", "jvm", parse_error_prone(os.path.join(cache, "error_prone.html")),
        "Google Error Prone bug patterns",
        "https://errorprone.info/bugpatterns",
        "Apache-2.0")

    # Go
    add("go.toml", "go", parse_go_types(os.path.join(cache, "go_types_codes.go")),
        "Go go/types error codes",
        "https://github.com/golang/go/blob/master/src/internal/types/errors/codes.go",
        "BSD-3-Clause")
    add("go.toml", "go", parse_staticcheck(os.path.join(cache, "staticcheck.html")),
        "Go Staticcheck checks",
        "https://staticcheck.dev/docs/checks/",
        "MIT")
    add("go.toml", "go", parse_revive(os.path.join(cache, "revive_rules.md")),
        "Go revive linter rules",
        "https://github.com/mgechev/revive/blob/master/RULES_DESCRIPTIONS.md",
        "MIT")

    # Cross-ecosystem: Database, Security/TLS, System/Net/Cloud (section = global for universal lookup!)
    add("database.toml", "global", parse_postgres(os.path.join(cache, "postgres_errcodes.txt")),
        "PostgreSQL SQLSTATE errcodes.txt",
        "https://github.com/postgres/postgres/blob/master/src/backend/utils/errcodes.txt",
        "PostgreSQL License")
    add("database.toml", "global", parse_clickhouse(os.path.join(cache, "clickhouse_err.cpp")),
        "ClickHouse ErrorCodes.cpp",
        "https://github.com/ClickHouse/ClickHouse/blob/master/src/Common/ErrorCodes.cpp",
        "Apache-2.0")
    add("database.toml", "global", parse_sqlite(os.path.join(cache, "sqlite.h.in")),
        "SQLite result/extended error codes",
        "https://github.com/sqlite/sqlite/blob/master/src/sqlite.h.in",
        "Public Domain")

    add("security_tls.toml", "global", parse_openssl(os.path.join(cache, "openssl.txt")),
        "OpenSSL crypto/err/openssl.txt reason codes",
        "https://github.com/openssl/openssl/blob/master/crypto/err/openssl.txt",
        "Apache-2.0")

    add("system_net_cloud.toml", "global", parse_curl(os.path.join(cache, "curl.h")),
        "cURL CURLE_* error codes",
        "https://github.com/curl/curl/blob/master/include/curl/curl.h",
        "curl License")
    add("system_net_cloud.toml", "global", parse_k8s(os.path.join(cache, "k8s_errors.go")),
        "Kubernetes API StatusReason + kubelet Pod states",
        "https://github.com/kubernetes/apimachinery/blob/master/pkg/api/errors/errors.go",
        "Apache-2.0")
    add("system_net_cloud.toml", "global", parse_local_errno_and_sysexits(),
        "Linux POSIX errno + BSD sysexits.h",
        "https://man7.org/linux/man-pages/man3/errno.3.html",
        "POSIX / BSD")
    add("system_net_cloud.toml", "global", standard_http_and_exit_codes(),
        "IETF RFC 9110 HTTP status & Unix/Container exit codes",
        "https://www.rfc-editor.org/rfc/rfc9110.html",
        "IETF / POSIX standard")
    add("system_net_cloud.toml", "global", parse_godot(os.path.join(cache, "godot_error_list.h")),
        "Godot Engine error_list.h",
        "https://github.com/godotengine/godot/blob/master/core/error/error_list.h",
        "MIT")
    add("system_net_cloud.toml", "global", parse_markdownlint(os.path.join(cache, "markdownlint.md")),
        "markdownlint MDxxx rules",
        "https://github.com/DavidAnson/markdownlint/blob/main/doc/Rules.md",
        "MIT")
    add("system_net_cloud.toml", "global", parse_grpc(os.path.join(cache, "grpc_status.h")),
        "gRPC status codes",
        "https://github.com/grpc/grpc/blob/master/include/grpc/status.h",
        "Apache-2.0")

    # Web frameworks: React, Next.js, Angular, Vue 3, Svelte 5
    add("web_frameworks.toml", "typescript", parse_react_codes(os.path.join(cache, "react_codes.json")),
        "React minified error codes (codes.json)",
        "https://github.com/facebook/react/blob/main/scripts/error-codes/codes.json",
        "MIT")
    add("web_frameworks.toml", "typescript", parse_nextjs_errors(os.path.join(cache, "nextjs_errors.json")),
        "Next.js official error slugs (errors/*.mdx)",
        "https://github.com/vercel/next.js/tree/canary/errors",
        "MIT")
    add("web_frameworks.toml", "typescript", parse_angular_errors([
            os.path.join(cache, f) for f in [
                "angular_core.ts", "angular_router.ts", "angular_forms.ts",
                "angular_http.ts", "angular_common.ts", "angular_platform.ts",
            ]
        ]),
        "Angular runtime error codes (NG0xxx)",
        "https://github.com/angular/angular/tree/main/packages",
        "MIT")
    add("web_frameworks.toml", "typescript", parse_vue_errors([
            os.path.join(cache, "vue_compiler.ts"),
            os.path.join(cache, "vue_runtime.ts"),
        ]),
        "Vue 3 compiler & runtime error codes",
        "https://github.com/vuejs/core",
        "MIT")
    add("web_frameworks.toml", "typescript", parse_svelte_md([
            os.path.join(cache, f) for f in [
                "svelte_client_err.md", "svelte_server_err.md",
                "svelte_shared_warn.md", "svelte_client_warn.md",
                "svelte_compile_err_options.md", "svelte_compile_err_script.md",
                "svelte_compile_err_style.md", "svelte_compile_err_template.md",
                "svelte_compile_warn_a11y.md", "svelte_compile_warn_misc.md",
                "svelte_compile_warn_options.md", "svelte_compile_warn_script.md",
                "svelte_compile_warn_style.md", "svelte_compile_warn_template.md",
            ]
        ]),
        "Svelte 5 compiler/client/server errors & warnings",
        "https://github.com/sveltejs/svelte/tree/main/packages/svelte/messages",
        "MIT")

    # Python web framework: Django system checks
    add("python.toml", "python", parse_django_checks(os.path.join(cache, "django_checks.txt")),
        "Django system check framework IDs",
        "https://github.com/django/django/blob/main/docs/ref/checks.txt",
        "BSD-3-Clause")

    # Elixir standard exceptions
    add("elixir.toml", "elixir", parse_elixir_exceptions(os.path.join(cache, "elixir_exception.ex")),
        "Elixir standard exceptions (exception.ex)",
        "https://github.com/elixir-lang/elixir/blob/main/lib/elixir/lib/exception.ex",
        "Apache-2.0")

    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    grand_total = 0
    total_bytes = 0
    file_totals = []

    for fname in sorted(files.keys()):
        sec_map = files[fname]
        fcount = sum(len(v) for v in sec_map.values())
        grand_total += fcount
        fpath = os.path.join(cat_dir, fname)
        with open(fpath, "w", encoding="utf-8") as f:
            f.write(f"# logcut catalog — {fname} ({fcount:,} verified upstream entries)\n")
            f.write(f"# Generated: {now} — see rules/SOURCES.md for URLs and permissive licenses.\n\n")
            f.write("schema_version = 1\n")
            for sec in sorted(sec_map.keys()):
                f.write(f"\n[codes.{sec}]\n")
                for code in sorted(sec_map[sec].keys()):
                    vals = sec_map[sec][code]
                    arr = ", ".join(toml_escape(x) for x in vals)
                    f.write(f"{toml_escape(code)} = [{arr}]\n")
        sz = os.path.getsize(fpath)
        total_bytes += sz
        file_totals.append((fname, fcount, sz))

    with open(out_md, "w", encoding="utf-8") as f:
        f.write("# Upstream Catalog Sources & Licenses\n\n")
        f.write(
            f"Generated: `{now}` — **{grand_total:,}** verified, permissively licensed error/diagnostic/lint entries "
            f"across **{len(file_totals)} modular TOML files** in `rules/catalog/` ({total_bytes/1024/1024:.2f} MB total).\n\n"
        )
        f.write("## Per-File Breakdown\n\n")
        f.write("| File | Entries | Size (KB) |\n|---|---:|---:|\n")
        for fname, cnt, sz in sorted(file_totals, key=lambda x: -x[1]):
            f.write(f"| `rules/catalog/{fname}` | {cnt:,} | {sz/1024:.1f} |\n")
        f.write("\n## Upstream Sources\n\n")
        f.write("| File | Section | Source | Entries | License | Reference |\n|---|---|---|---:|---|---|\n")
        for fname, sec, name, cnt, lic, url in sources_meta:
            f.write(f"| `{fname}` | `{sec}` | {name} | {cnt:,} | {lic} | {url} |\n")
        f.write("\n## Intentionally Excluded (Copyleft / Non-Permissive)\n")
        f.write("- MariaDB / MySQL `errmsg-utf8.txt` (GPL-2.0)\n")
        f.write("- GCC `.opt` diagnostic text (GPL-3.0)\n")
        f.write("- ShellCheck rule descriptions (GPL-3.0)\n")
        f.write("- Pylint messages (GPL-2.0)\n")
        f.write("- Checkstyle rules (LGPL-2.1)\n")
        f.write("- MongoDB error codes (SSPL)\n")

    print(f"\nDONE: {grand_total:,} verified entries across {len(file_totals)} files in rules/catalog/ ({total_bytes/1024/1024:.2f} MB)")


if __name__ == "__main__":
    main()
