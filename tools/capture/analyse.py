"""Summarise a scanner capture: control calls, SCSI sequence, status changes, UDP.

Usage: python -I analyse.py <scan.pcapng> [identity.json]

Prints no identifiers. Images go next to the capture (scanN-side00.jpg / side80.jpg).
Host ID, host MAC, registration body, JSON bodies and the E9/D4 blocks go to identity.json
(default: captures/identity.json). Both stay out of git.
"""
import collections
import json
import os
import struct
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'ssnr'))
from frames import scsi_reply, sense, split_frames  # noqa: E402
from pcap import read_pcapng, tcp_streams, udp_datagrams  # noqa: E402



def scanner_ip():
    """Scanner address from captures/scanner.json (written by `onyxscan find`)."""
    root = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..'))
    with open(os.path.join(root, 'captures', 'scanner.json'), encoding='utf-8') as f:
        return bytes(int(x) for x in json.load(f)['ip'].split('.'))
CONTROL, SCAN = 53219, 53218
BUTTON_WINDOW_US = 3_000_000


def _frames(buf):
    try:
        return split_frames(bytearray(buf))
    except ValueError:
        return []


def _json_keys(blob):
    try:
        obj = json.loads(blob.split(b'\0')[0])
    except ValueError:
        return None

    def walk(o, pre=''):
        if isinstance(o, dict):
            for k, v in o.items():
                yield pre + k
                yield from walk(v, pre + k + '.')
        elif isinstance(o, list) and o:
            yield from walk(o[0], pre + '[].')
    return sorted(set(walk(obj))), obj


def _control(stream, identity, t0):
    reqs, reps = _frames(stream.to_scanner), _frames(stream.from_scanner)[1:]
    out = []
    for i, f in enumerate(reqs):
        cmd = struct.unpack('>I', f[8:12])[0]
        body, rep = f[32:], reps[i] if i < len(reps) else b''
        identity.setdefault('host_mac', f[16:22].hex())
        entry = {'t': round((stream.start - t0) / 1e6, 2), 'cmd': f'0x{cmd:02x}', 'reply_len': len(rep)}
        if cmd == 0x11 and len(body) >= 84:
            identity['host_id'] = body[76:84].hex()
            identity['host_port'] = struct.unpack('>H', body[18:20])[0]
            identity['register_body'] = body.hex()
            entry.update(flag=struct.unpack('>I', body[4:8])[0], status=rep[12:16].hex())
        if cmd == 0x41 and len(body) >= 20:
            sub = f'0x{struct.unpack(">H", body[4:6])[0]:04x}'
            entry['sub'] = sub
            req = _json_keys(body[20:])
            res = _json_keys(rep[36:]) if len(rep) > 36 else None
            entry['req_keys'] = req[0] if req else None
            entry['rep_keys'] = res[0] if res else None
            identity.setdefault('json_calls', []).append(
                {'sub': sub, 'request': req[1] if req else None, 'reply': res[1] if res else None})
        out.append(entry)
    return out


def _scan(stream, t0, outdir, scans, identity):
    reqs, reps = _frames(stream.to_scanner), _frames(stream.from_scanner)[1:]
    starts = [off for off, _ in stream.marks_to]
    times = [ts for _, ts in stream.marks_to]
    events, last_c2, cur, last_button = [], None, None, None
    pos = 0
    for i, f in enumerate(reqs):
        ts = next((times[j] for j in range(len(starts) - 1, -1, -1) if starts[j] <= pos), stream.start)
        pos += len(f)
        body = f[32:]
        cl, in_len, out_len = struct.unpack('>III', body[:12])
        cdb, out = body[16:16 + cl], body[32:32 + out_len]
        status, data = scsi_reply(reps[i]) if i < len(reps) else (-1, b'')
        t = round((ts - t0) / 1e6, 2)
        op = cdb[0]
        if op == 0xC2:
            state = (data[3:5].hex(), data[16:17].hex(), len(data))
            if len(data) > 4 and data[4] & 1:
                last_button = ts
            if state != last_c2:
                events.append({'t': t, 'c2': {'b3_4': state[0], 'state': state[1], 'len': state[2]}})
                last_c2 = state
            continue
        if op == 0xD5 and cur is None:
            pressed = last_button is not None and ts - last_button <= BUTTON_WINDOW_US
            cur = {'t': t, 'trigger': 'button' if pressed else 'pc', 'images': {}, 'cdbs': []}
            scans.append(cur)
        ev = {'t': t, 'cdb': cdb.hex(), 'in': in_len, 'out': len(out), 'status': status, 'data_len': len(data)}
        if op in (0xE9, 0xD4, 0xD5, 0xF1):
            ev['out_hex'] = out.hex()
        if op == 0x03 and len(data) >= 14:
            k, asc, ascq, eom, info = sense(data)
            ev['sense'] = f'{k}/{asc:02x}/{ascq:02x}' + (' EOM' if eom else '')
        if op == 0x28 and cl >= 6 and cdb[2] == 0x80:
            ev['image_info'] = data.hex()
        events.append(ev)
        if cur is not None:
            cur['cdbs'].append(cdb.hex())
            if op == 0xE9:
                cur['e9'] = out.hex()
            if op == 0xD4:
                cur['d4'] = out.hex()
            if op == 0x28 and cl >= 6 and cdb[2] == 0x00:
                cur['images'].setdefault(cdb[5], bytearray()).extend(data[2:])
            if op == 0xD6:
                cur = None
    return events


def analyse(path, outdir, identity_path, scanner=None):
    pkts = read_pcapng(path)
    t0 = pkts[0].ts if pkts else 0
    identity, scans = {}, []
    report = {'control': [], 'scan_events': [], 'udp': [], 'scans': []}
    scanner = scanner or scanner_ip()
    for s in tcp_streams(pkts, scanner):
        if s.scanner_port == CONTROL:
            report['control'] += _control(s, identity, t0)
        elif s.scanner_port == SCAN:
            report['scan_events'].append(_scan(s, t0, outdir, scans, identity))
    counts = collections.Counter()
    first = {}
    for d in udp_datagrams(pkts, scanner):
        key = (d.direction, d.sport if d.direction == 'from_scanner' else '*', d.dport,
               len(d.payload), d.payload[:4].hex(), d.payload[4:8].hex())
        counts[key] += 1
        first.setdefault(key, round((d.ts - t0) / 1e6, 2))
    report['udp'] = [{'t': first[k], 'n': n, 'key': list(k)} for k, n in sorted(counts.items(), key=lambda x: first[x[0]])]
    identity['scans'] = []
    for n, sc in enumerate(scans, 1):
        files = {}
        for side, blob in sc.pop('images').items():
            name = f'scan{n}-side{side:02x}.jpg'
            with open(os.path.join(outdir, name), 'wb') as f:
                f.write(bytes(blob))
            files[name] = {'bytes': len(blob), 'jpeg': blob[:3] == b'\xff\xd8\xff', 'eoi': bytes(blob).rstrip(b'\0').endswith(b'\xff\xd9')}
        identity['scans'].append({k: sc.get(k) for k in ('trigger', 'e9', 'd4', 'cdbs')})
        report['scans'].append({'t': sc['t'], 'trigger': sc['trigger'], 'e9': sc.get('e9'), 'd4': sc.get('d4'), 'files': files})
    with open(identity_path, 'w', encoding='utf-8') as f:
        json.dump(identity, f, indent=2)
    return report


def main(argv):
    path = argv[1]
    root = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..'))
    ident = argv[2] if len(argv) > 2 else os.path.join(root, 'captures', 'identity.json')
    report = analyse(path, os.path.dirname(os.path.abspath(path)), ident)
    for c in report['control']:
        print('CTRL', json.dumps(c, ensure_ascii=False))
    for i, evs in enumerate(report['scan_events'], 1):
        print(f'SCAN-CONNECTION {i}')
        for e in evs:
            print('  ', json.dumps(e))
    for u in report['udp']:
        print('UDP ', json.dumps(u))
    for s in report['scans']:
        print('RESULT', json.dumps(s))


if __name__ == '__main__':
    main(sys.argv)
