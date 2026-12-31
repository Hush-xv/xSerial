"""Trice host scenarios. No access to an MCU project or a serial driver."""
from dataclasses import dataclass
from pathlib import Path
import os
import re
import subprocess as sp

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FIXTURES = HERE / "fixtures"


@dataclass(frozen=True)
class Profile:
    name: str
    kind: str
    frame: str
    big: bool = False
    cycle: bool = True
    stream: int = 0

    @property
    def direct(self):
        return self.kind in ("STACK", "STATIC")

    @property
    def files(self):
        return ("capture", "edges", "threads") if self.direct else ("capture", "edges")

    @property
    def rust_mode(self):
        return ("TCOBSv1" if self.frame == "TCOBS" else self.frame) + ("-d16" if self.direct else "")


PROFILES = [
    Profile(f"{k}-{f}", k, f)
    for k in ("STATIC", "DOUBLE", "STACK", "RING")
    for f in ("TCOBS", "COBS", "NONE")
] + [
    Profile("BE", "STATIC", "TCOBS", big=True),
    Profile("FIXED", "STATIC", "COBS", cycle=False),
    Profile("WAVE", "STATIC", "TCOBS", stream=1),
    Profile("SEQ", "STATIC", "TCOBS", stream=2),
]


def generate(dest):
    """Compile the PC-only harness in a new run directory. Never replace fixtures."""
    emitter = HERE / "emitter"
    upstream = HERE / "upstream"
    if not emitter.is_dir() or not upstream.is_dir():
        raise RuntimeError(
            "missing optional C sources (emitter/ or upstream/); omit --generate to test with fixtures/"
        )
    vs = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    install = sp.check_output([vs, "-latest", "-products", "*", "-requires",
                               "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                               "-property", "installationPath", "-utf8"], timeout=10).decode().strip()
    vc = Path(install) / "VC/Auxiliary/Build/vcvars64.bat"
    if not install or not vc.is_file():
        raise RuntimeError("MSVC x64 build tools required for --generate")
    dest.mkdir()
    # Translate GCC diagnostics for MSVC C11 in a disposable copy only.
    source = (upstream / "trice.c").read_text(encoding="utf8")
    (dest / "trice.c").write_text(re.sub(r'^#warning (.*)$', r'#pragma message("\1")',
                                         source, flags=re.M), encoding="utf8")
    compiler = dest / "build.cmd"
    compiler.write_text('@echo off\ncall "%VC_BOOT%" >nul\nif errorlevel 1 exit /b 1\n'
                        'cl @flags.rsp\nexit /b %errorlevel%\n', encoding="ascii")
    sources = [emitter / "emit.c", emitter / "trice_test.c", dest / "trice.c",
               *sorted(p for p in upstream.glob("*.c") if p.name != "trice.c")]
    for p in PROFILES:
        work = dest / p.name
        work.mkdir()
        flags = [
            "/nologo", "/utf-8", "/std:c11", "/Zc:preprocessor", "/O1", "/W0",
            "/D_CRT_SECURE_NO_WARNINGS", "/I" + str(emitter), "/I" + str(upstream),
            "/DFRAME=TRICE_FRAMING_" + p.frame, f"/DBIG={int(p.big)}",
            f"/DCYCLE={int(p.cycle)}", f"/DDEFER={int(not p.direct)}",
            f"/DBUFFER_KIND=TRICE_{p.kind}_BUFFER", f"/DTRICE_TEST_STREAM={p.stream}",
            *map(str, sources), "/Fe:emit.exe",
        ]
        (work / "flags.rsp").write_text(sp.list2cmdline(flags), encoding="utf-16")
        with (work / "build.log").open("wb") as log:
            sp.run(["cmd.exe", "/d", "/c", r"..\build.cmd"], cwd=work,
                   env=dict(os.environ, VC_BOOT=str(vc)), stdout=log,
                   stderr=sp.STDOUT, timeout=90, check=True)
        sp.run([work / "emit.exe"], cwd=work, timeout=15, check=True)
        print("generated", p.name, flush=True)
