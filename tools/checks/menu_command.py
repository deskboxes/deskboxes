"""Menu entries of other apps that have a submenu: they show, and they do something.

Starts tools/menu-command (it stands for such an app) and asks the menu program for the menus of
the desktop, of a folder's background, of a file, of two files and of a folder, then runs an entry
of its submenu, which has to get the selection (on a background: the folder) and the folder shown.
Shows no window and runs nothing else.

    cargo build -p menu-command; .\\build.ps1 -Only shellhost
    python tools/checks/menu_command.py
"""
import os, subprocess, sys, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HOST = ROOT / 'out/Debug/shellhost/deskboxes-shellhost.exe'
SERVER = ROOT / 'target/debug/menu-command.exe'
CLSID = '{5B0D0C9E-0D0B-4C1E-9F57-DBE5B0C50001}'


def main():
    wrong = 0
    with tempfile.TemporaryDirectory(prefix='deskboxes-menucmd') as d:
        d = Path(d).resolve()
        did = d / 'did.txt'
        a, b = d / 'a.txt', d / 'b.txt'
        a.write_text('a'); b.write_text('b')
        desktop = subprocess.run(['powershell', '-NoProfile', '-Command', "[Environment]::GetFolderPath('Desktop')"],
                                 capture_output=True, text=True).stdout.strip()
        sub = d / 'sub'
        sub.mkdir()
        cases = [('the desktop', ['--background'], desktop, desktop),
                 ("a folder's background", ['--background', '--folder', str(d)], str(d), str(d)),
                 ('a file', ['--items', str(a)], str(a), str(d)),
                 ('two files', ['--items', str(a), str(b)], str(a), str(d)),
                 ('a folder', ['--items', str(sub)], str(sub), str(d))]
        server = subprocess.Popen([str(SERVER), r'C:\Windows\explorer.exe,0', str(did)], stdout=subprocess.PIPE, text=True)
        try:
            assert server.stdout.readline().strip() == CLSID
            env = dict(os.environ, DBX_PROFILE=str(d / 'profile'))
            (d / 'profile').mkdir()
            for name, args, selected, shown in cases:
                did.unlink(missing_ok=True)
                r = subprocess.run([str(HOST), '--dump-menu', '--command', CLSID, '--run', r'Test items\Second', *args],
                                   env=env, timeout=60)
                got = did.read_text(encoding='utf8').strip('\r\n') if did.exists() else ''
                ok = r.returncode == 0 and got.lower() == f'second\t{selected}\t{shown}'.lower()
                wrong += not ok
                print('ok   ' if ok else 'WRONG', name, '' if ok else f'exit {r.returncode}, did: {got!r}')
        finally:
            server.kill()
    return 1 if wrong else 0


if __name__ == '__main__':
    sys.exit(main())
