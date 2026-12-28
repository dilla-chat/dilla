#!/usr/bin/env python3
"""Runs the probe's app on the emulator and prints what it measured.
measure.py <serial> <apk> <seeded folder> <out.json> client|core|none <times> [extras of `am start`…]
The seeded folder is put into the app's own folder before the first run, and the app removed by `measure.py <serial> clean`."""
import json, subprocess, sys, time

APP = 'chat.dilla.probe'

def adb(serial, *args, stdin=None, ok=True):
    r = subprocess.run(['adb', '-s', serial, *args], stdin=stdin, capture_output=True)
    if ok and r.returncode: sys.exit(f'{args[0]}: {r.stderr.decode()[-300:]}')
    return r.stdout.decode()

def put(serial, folder):
    tar = subprocess.Popen(['tar', '-C', folder, '-c', 'reader', 'keys.txt'], stdout=subprocess.PIPE)
    adb(serial, 'shell', '-T', f"run-as {APP} sh -c 'mkdir -p files; cd files; rm -rf reader keys.txt; tar -x'", stdin=tar.stdout)

def once(serial, run, extras):
    adb(serial, 'shell', f'am force-stop {APP}')
    adb(serial, 'shell', f"run-as {APP} rm -f files/result.json")
    adb(serial, 'shell', f'am start -W -n {APP}/probe.ProbeActivity --es run {run} ' + ' '.join(extras))
    for _ in range(400):
        text = adb(serial, 'shell', f"run-as {APP} sh -c 'cat files/result.json 2>/dev/null || true'")
        if text.strip(): return json.loads(text)
        time.sleep(0.25)
    sys.exit(f'{run}: no answer')

def main():
    serial = sys.argv[1]
    if sys.argv[2] == 'clean': return print(adb(serial, 'uninstall', APP, ok=False))
    apk, folder, out, run, times, extras = *sys.argv[2:7], sys.argv[7:]
    if apk != '-': print(adb(serial, 'install', '-r', apk).strip().splitlines()[-1])
    if folder != '-': put(serial, folder)
    results = [once(serial, run, extras) for _ in range(int(times))]
    json.dump(results, open(out, 'w'), indent=1)
    flat = {}
    def walk(prefix, v):
        if isinstance(v, dict): [walk(f'{prefix}{k}.', x) for k, x in v.items()]
        elif isinstance(v, list): [walk(prefix, x) for x in v]
        elif isinstance(v, (int, float)): flat.setdefault(prefix[:-1], []).append(v)
        else: print(prefix[:-1], v)
    for r in results: walk('', r)
    for k, v in flat.items():
        v.sort(); print(f'{k:28} n {len(v):4}  median {v[len(v)//2]:10.1f}  max {v[-1]:10.1f}')
main()
