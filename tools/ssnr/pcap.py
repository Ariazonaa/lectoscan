"""Minimal pcapng reader for pktmon captures: Ethernet, IPv4, TCP and UDP to and from one scanner.

pktmon can log the same packet at several components, so duplicates are dropped.
"""
import struct
from dataclasses import dataclass, field


@dataclass
class Packet:
    ts: int          # microseconds (pktmon default resolution)
    data: bytes      # Ethernet frame


@dataclass
class Datagram:
    ts: int
    direction: str   # 'from_scanner' | 'to_scanner'
    sport: int
    dport: int
    payload: bytes


@dataclass
class Stream:
    host_port: int
    scanner_port: int
    start: int
    end: int
    to_scanner: bytes = b''
    from_scanner: bytes = b''
    # (offset in from_scanner/to_scanner, timestamp) for each new chunk
    marks_to: list = field(default_factory=list)
    marks_from: list = field(default_factory=list)


def read_pcapng(path) -> list[Packet]:
    with open(path, 'rb') as f:
        data = f.read()
    pos, end, out = 0, '<', []
    while pos + 12 <= len(data):
        if data[pos:pos + 4] == b'\x0a\x0d\x0d\x0a':
            end = '<' if data[pos + 8:pos + 12] == b'\x4d\x3c\x2b\x1a' else '>'
        btype, blen = struct.unpack(end + 'II', data[pos:pos + 8])
        if blen < 12 or pos + blen > len(data):
            break
        if btype == 6:
            _, hi, lo, cap, _ = struct.unpack(end + 'IIIII', data[pos + 8:pos + 28])
            out.append(Packet((hi << 32) | lo, data[pos + 28:pos + 28 + cap]))
        pos += blen
    return out


def _ipv4(pkt: Packet, scanner_ip: bytes):
    raw = pkt.data
    if len(raw) < 34 or raw[12:14] != b'\x08\x00':
        return None
    ip = raw[14:]
    ihl = (ip[0] & 15) * 4
    total = struct.unpack('>H', ip[2:4])[0]
    src, dst = ip[12:16], ip[16:20]
    if scanner_ip not in (src, dst):
        return None
    direction = 'from_scanner' if src == scanner_ip else 'to_scanner'
    return direction, ip[9], ip[4:6], ip[ihl:total]


def udp_datagrams(pkts: list[Packet], scanner_ip: bytes) -> list[Datagram]:
    seen, out = set(), []
    for p in pkts:
        r = _ipv4(p, scanner_ip)
        if not r or r[1] != 17:
            continue
        direction, _, ident, seg = r
        key = (direction, ident, seg)
        if key in seen:
            continue
        seen.add(key)
        sport, dport = struct.unpack('>HH', seg[:4])
        out.append(Datagram(p.ts, direction, sport, dport, seg[8:]))
    return out


def _assemble(segments: dict[int, tuple[int, bytes]]):
    out, marks, nxt = bytearray(), [], None
    for seq in sorted(segments):
        ts, payload = segments[seq]
        if nxt is None:
            nxt = seq
        if seq > nxt:  # lost data: keep offsets honest with zeros
            out += bytes(seq - nxt)
            nxt = seq
        skip = nxt - seq
        if skip < len(payload):
            marks.append((len(out), ts))
            out += payload[skip:]
            nxt = seq + len(payload)
    return bytes(out), marks


def _relative(c: dict, direction: str) -> dict[int, tuple[int, bytes]]:
    """Segments keyed by their offset from the direction's first byte: right after the SYN if one
    was seen (earlier bytes are old retransmissions), otherwise the lowest segment."""
    segs = c[direction]
    if not segs:
        return {}
    ref = c['ref'][direction]
    syn = c['base'].get(direction)
    if syn is not None:
        start = ((syn - ref + 0x80000000) & 0xFFFFFFFF) - 0x80000000
    else:
        start = min(segs)
    return {d - start: v for d, v in segs.items() if d >= start}


def tcp_streams(pkts: list[Packet], scanner_ip: bytes) -> list[Stream]:
    """One Stream per TCP connection, in order of first packet.

    Sequence numbers are taken relative to each direction's first byte, so a connection that
    crosses 2**32 stays in order. A new SYN from the host on a port pair that was used before
    (different initial sequence number) starts a new connection instead of being glued on.
    """
    conns: dict[tuple[int, int], list[dict]] = {}
    for p in pkts:
        r = _ipv4(p, scanner_ip)
        if not r or r[1] != 6:
            continue
        direction, _, _, seg = r
        sport, dport, seq = struct.unpack('>HHI', seg[:8])
        flags = seg[13]
        payload = seg[(seg[12] >> 4) * 4:]
        key = (dport, sport) if direction == 'from_scanner' else (sport, dport)
        lst = conns.setdefault(key, [])
        syn = bool(flags & 0x02)
        new_conn = syn and direction == 'to_scanner' and lst and lst[-1].get('isn') != seq
        if not lst or new_conn:
            lst.append({'start': p.ts, 'end': p.ts, 'base': {}, 'to_scanner': {}, 'from_scanner': {}})
        c = lst[-1]
        c['end'] = max(c['end'], p.ts)
        c['start'] = min(c['start'], p.ts)
        if syn:
            if direction == 'to_scanner':
                c.setdefault('isn', seq)
            # data of this direction starts right after the SYN
            c['base'].setdefault(direction, (seq + 1) & 0xFFFFFFFF)
        if payload:
            ref = c.setdefault('ref', {}).setdefault(direction, seq)
            # signed distance to the first segment seen, so 2**32 wrap-around keeps the order
            d = ((seq - ref + 0x80000000) & 0xFFFFFFFF) - 0x80000000
            old = c[direction].get(d)
            if old is None or len(payload) > len(old[1]):
                c[direction][d] = (p.ts if old is None else old[0], payload)
    streams = []
    for (host_port, scanner_port), lst in conns.items():
        for c in lst:
            to_s, mt = _assemble(_relative(c, 'to_scanner'))
            from_s, mf = _assemble(_relative(c, 'from_scanner'))
            streams.append(Stream(host_port, scanner_port, c['start'], c['end'], to_s, from_s, mt, mf))
    streams.sort(key=lambda s: s.start)
    return streams
