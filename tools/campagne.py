#!/usr/bin/env python3
"""Campagnes de validation locales de sfcrecomp, un rapport par jeu.

  recomp : interpréteur contre recompilé (vidéo, audio, état final)
  mesen  : interpréteur contre MesenCE (vidéo)
  boot   : démarrage seul, pour dresser une matrice de compatibilité

Les ROMs sont copiées dans un dossier temporaire : aucune sauvegarde ni aucun
patch voisin n'est lu ou modifié. Les rapports contiennent des titres de jeux
et restent hors du dépôt. Voir docs/TESTING.md.
"""
import argparse
import concurrent.futures as futures
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Sans cela, une passe relirait le `.srm` laissé par la précédente.
ENV = {**os.environ, "SFCRECOMP_NO_SRAM": "1"}
ROM_EXTENSIONS = {".sfc", ".smc"}
# Script d'entrées générique de 630 frames : menus puis déplacement.
INPUT = ("none:240 start:5 none:60 start:5 none:60 a:5 none:60 right:60 b:10 "
         "none:60 start:5 none:60")
INPUT_FRAMES = sum(int(part.split(":")[1]) for part in INPUT.split())


def run(cmd, timeout):
    """Exécute `cmd` ; renvoie (code, stdout, stderr), code None si délai."""
    try:
        p = subprocess.run([str(c) for c in cmd], capture_output=True,
                           text=True, errors="replace", timeout=timeout, env=ENV)
        return p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired:
        return None, "", "délai dépassé"


def hashes(out):
    return [line.split()[2] for line in out.splitlines() if line.startswith("HASH ")]


def first_diff(a, b):
    return next((i + 1 for i, (x, y) in enumerate(zip(a, b)) if x != y), None)


def codegen_key():
    """Empreinte du générateur : invalide le cache des projets recompilés."""
    h = hashlib.sha256()
    sources = ROOT / "crates/sfcrecomp-recomp"
    for path in sorted(sources.rglob("*")):
        if path.is_file() and path.suffix in {".rs", ".h", ".c"} and path.name != "runtime.rs":
            h.update(path.read_bytes())
    return h.hexdigest()[:12]


def failure(code, err):
    last = (err.strip().splitlines() or ["?"])[-1]
    return f"code {code} : {last[:100]}"


def emulate(args, rom, extra, timeout=None):
    return run([args.bin, "run", "--headless", "--no-patch", "--frames", args.frames,
                "--hash-frames", *args.input_args, *extra, rom], timeout or args.timeout)


def check_recomp(args, rom, work):
    key = hashlib.sha256(rom.read_bytes()).hexdigest()[:16]
    project = args.cache / f"{key}-{args.codegen}"
    if not (project / "manifest.json").is_file():
        # Génération dans un dossier provisoire : un échec ne pollue pas le cache.
        build = work / "projet"
        code, _, err = run(["nice", args.bin, "recompile", "--no-patch", "--no-overrides",
                            "-o", build, rom], 900)
        if code != 0:
            return "ÉCHEC", "recompile : " + failure(code, err)
        shutil.rmtree(project, ignore_errors=True)
        shutil.copytree(build, project)
    results = []
    for name, backend in (("i", []), ("r", ["--recompiled", project])):
        wav, state = work / f"{name}.wav", work / f"{name}.state"
        code, out, err = emulate(args, rom, ["--dump-audio", wav, "--save-state", state, *backend])
        if code != 0:
            return "ÉCHEC", failure(code, err)
        results.append((hashes(out), wav.read_bytes(), state.read_bytes()))
    (hi, wi, si), (hr, wr, sr) = results
    if len(hi) != args.frames:
        return "ÉCHEC", f"{len(hi)} frames sur {args.frames}"
    diffs = []
    if hi != hr:
        diffs.append(f"vidéo dès la frame {first_diff(hi, hr)}")
    if wi != wr:
        diffs.append("audio")
    if si != sr:
        diffs.append("état final")
    return ("DIFF", ", ".join(diffs)) if diffs else ("OK", f"{len(set(hi))} images distinctes")


def check_mesen(args, rom, _work):
    code, out, err = emulate(args, rom, [])
    if code != 0:
        return "ÉCHEC", failure(code, err)
    ours = hashes(out)
    code, out, err = run([ROOT / "tools/run-mesen-harness.sh", rom, args.frames, args.timeout],
                         args.timeout + 20)
    ref = hashes(out)
    if code != 0 or len(ref) != args.frames:
        return "ÉCHEC", "MesenCE : " + failure(code, err)
    same = sum(x == y for x, y in zip(ours, ref))
    if same == args.frames:
        return "OK", f"{len(set(ours))} images distinctes"
    return "DIFF", f"{same}/{args.frames} identiques, dès la frame {first_diff(ours, ref)}"


def check_boot(args, rom, _work):
    code, out, err = emulate(args, rom, [])
    if code != 0:
        return "ÉCHEC", failure(code, err)
    count = len(set(hashes(out)))
    chip = re.search(r"sfcrecomp: (DSP-\d) :", err)
    detail = f"{count} images distinctes" + (f", {chip[1]}" if chip else "")
    return ("FIGÉ" if count <= 2 else "OK"), detail


CHECKS = {"recomp": check_recomp, "mesen": check_mesen, "boot": check_boot}


def check(args, rom):
    with tempfile.TemporaryDirectory(prefix="sfcrecomp-", dir=args.tmp) as tmp:
        work = Path(tmp)
        copy = work / f"rom{rom.suffix.lower()}"
        shutil.copyfile(rom, copy)
        try:
            return CHECKS[args.mode](args, copy, work)
        except OSError as e:
            return "ÉCHEC", str(e)


def collect(paths, one_per_title):
    roms = []
    for path in paths:
        if path.is_dir():
            roms += sorted(p for p in path.rglob("*") if p.suffix.lower() in ROM_EXTENSIONS)
        else:
            roms.append(path)
    if not one_per_title:
        return roms
    # Un dump vérifié [!] par titre, sans marqueur de mauvais dump ni de hack.
    best = {}
    for rom in roms:
        title = re.split(r"[(\[]", rom.stem)[0].strip().lower()
        suspect = re.search(r"\[[bhfotpT][^\]]*\]|\(.*Hack.*\)|\(Beta\)", rom.name) is not None
        rank = ("[!]" not in rom.name, suspect, len(rom.name), rom.name)
        if title not in best or rank < best[title][0]:
            best[title] = (rank, rom)
    return [rom for _, rom in sorted(best.values(), key=lambda item: item[1].name)]


def main():
    p = argparse.ArgumentParser(description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode", choices=CHECKS)
    p.add_argument("roms", nargs="+", type=Path, help="ROMs ou dossiers")
    p.add_argument("--frames", type=int, help="frames (défaut : 700, 300 pour mesen et boot)")
    p.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 4))
    p.add_argument("--no-input", action="store_true", help="aucune entrée manette")
    p.add_argument("--one-per-title", action="store_true", help="un seul dump par titre")
    p.add_argument("--report", type=Path, help="rapport TSV, hors du dépôt")
    p.add_argument("--timeout", type=int, default=120, help="secondes par exécution")
    p.add_argument("--bin", type=Path, default=ROOT / "target/release/sfcrecomp")
    p.add_argument("--tmp", type=Path, help="dossier temporaire")
    p.add_argument("--cache", type=Path, default=Path(
        os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "sfcrecomp/campagne")
    args = p.parse_args()
    if not args.bin.is_file():
        p.error(f"{args.bin} absent : lancer `cargo build --release --locked`")
    args.frames = args.frames or (700 if args.mode == "recomp" else 300)
    # MesenCE ne reçoit pas d'entrées : la comparaison se fait sans.
    use_input = args.mode == "recomp" and not args.no_input
    if use_input and args.frames < INPUT_FRAMES:
        p.error(f"--frames doit valoir au moins {INPUT_FRAMES} avec les entrées (ou --no-input)")
    args.input_args = ["--input", INPUT] if use_input else []
    if args.mode == "recomp":
        args.codegen = codegen_key()
        args.cache.mkdir(parents=True, exist_ok=True)

    roms = collect(args.roms, args.one_per_title)
    if not roms:
        p.error("aucune ROM trouvée")
    rows, counts = [], {}
    with futures.ThreadPoolExecutor(args.jobs) as pool:
        jobs = {pool.submit(check, args, rom): rom for rom in roms}
        for job in futures.as_completed(jobs):
            status, detail = job.result()
            rows.append((jobs[job].name, status, detail))
            counts[status] = counts.get(status, 0) + 1
            if status != "OK" or len(roms) <= 50:
                print(f"{status:6} {jobs[job].name} : {detail}", flush=True)
    if args.report:
        args.report.write_text("".join("\t".join(row) + "\n" for row in sorted(rows)),
                               encoding="utf-8")
    print(f"Bilan {args.mode}, {args.frames} frames : "
          + ", ".join(f"{n} {status}" for status, n in sorted(counts.items())))
    return 0 if set(counts) == {"OK"} else 1


if __name__ == "__main__":
    sys.exit(main())
