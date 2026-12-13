import os
import struct
import tempfile
import unittest

from pcap import read_pcapng, tcp_streams, udp_datagrams

SCANNER = bytes([192, 0, 2, 41])
HOST = bytes([192, 0, 2, 2])


def ipv4(src, dst, proto, payload, ident):
    head = struct.pack('>BBHHHBBH4s4s', 0x45, 0, 20 + len(payload), ident, 0, 64, proto, 0, src, dst)
    return head + payload


def tcp(sport, dport, seq, payload, flags=0x18):
    return struct.pack('>HHIIBBHHH', sport, dport, seq, 0, 5 << 4, flags, 65535, 0, 0) + payload


def udp(sport, dport, payload):
    return struct.pack('>HHHH', sport, dport, 8 + len(payload), 0) + payload


def ether(ip):
    return bytes(12) + b'\x08\x00' + ip


def block(btype, body):
    body += bytes(-len(body) % 4)
    n = 12 + len(body)
    return struct.pack('<II', btype, n) + body + struct.pack('<I', n)


def pcapng(frames):
    out = block(0x0A0D0D0A, struct.pack('<IHHq', 0x1A2B3C4D, 1, 0, -1))
    out += block(1, struct.pack('<HHI', 1, 0, 0))
    for i, f in enumerate(frames):
        out += block(6, struct.pack('<IIIII', 0, 0, 1000 * i, len(f), len(f)) + f)
    return out


class PcapTests(unittest.TestCase):
    def write(self, frames):
        fd, path = tempfile.mkstemp(suffix='.pcapng')
        os.write(fd, pcapng(frames))
        os.close(fd)
        self.addCleanup(os.remove, path)
        return path

    def test_reads_every_packet(self):
        path = self.write([ether(ipv4(HOST, SCANNER, 17, udp(55264, 52217, b'ssNR'), 1))] * 3)
        self.assertEqual(len(read_pcapng(path)), 3)

    def test_tcp_stream_reassembled_despite_duplicates_and_order(self):
        a = ether(ipv4(SCANNER, HOST, 6, tcp(53218, 50000, 100, b'hello '), 7))
        b = ether(ipv4(SCANNER, HOST, 6, tcp(53218, 50000, 106, b'world'), 8))
        c = ether(ipv4(HOST, SCANNER, 6, tcp(50000, 53218, 5, b'req'), 9))
        streams = tcp_streams(read_pcapng(self.write([b, a, a, c, b])), SCANNER)
        self.assertEqual(len(streams), 1)
        s = streams[0]
        self.assertEqual((s.host_port, s.scanner_port), (50000, 53218))
        self.assertEqual(s.from_scanner, b'hello world')
        self.assertEqual(s.to_scanner, b'req')

    def test_udp_duplicates_from_several_components_removed(self):
        p = ether(ipv4(SCANNER, HOST, 17, udp(52217, 55264, b'ssNR' + bytes(140)), 3))
        q = ether(ipv4(SCANNER, HOST, 17, udp(52217, 55264, b'ssNR' + bytes(140)), 4))
        d = udp_datagrams(read_pcapng(self.write([p, p, q])), SCANNER)
        self.assertEqual(len(d), 2)
        self.assertEqual(d[0].direction, 'from_scanner')
        self.assertEqual(len(d[0].payload), 144)
    def test_sequence_numbers_wrapping_past_2_32_stay_in_order(self):
        frames = [
            ether(ipv4(HOST, SCANNER, 6, tcp(50000, 53218, 0xFFFFFFF0, b'A' * 16), 1)),
            ether(ipv4(HOST, SCANNER, 6, tcp(50000, 53218, 0x00000000, b'B' * 8), 2)),
        ]
        streams = tcp_streams(read_pcapng(self.write(frames)), SCANNER)
        self.assertEqual(len(streams), 1)
        self.assertEqual(streams[0].to_scanner, b'A' * 16 + b'B' * 8)

    def test_a_reused_port_pair_starts_a_new_connection(self):
        syn, fin = 0x02, 0x11
        frames = [
            ether(ipv4(HOST, SCANNER, 6, tcp(50001, 53219, 100, b'', syn), 1)),
            ether(ipv4(HOST, SCANNER, 6, tcp(50001, 53219, 101, b'one'), 2)),
            ether(ipv4(HOST, SCANNER, 6, tcp(50001, 53219, 104, b'', fin), 3)),
            ether(ipv4(HOST, SCANNER, 6, tcp(50001, 53219, 9000, b'', syn), 4)),
            ether(ipv4(HOST, SCANNER, 6, tcp(50001, 53219, 9001, b'two'), 5)),
        ]
        streams = tcp_streams(read_pcapng(self.write(frames)), SCANNER)
        self.assertEqual([s.to_scanner for s in streams], [b'one', b'two'])


if __name__ == '__main__':
    unittest.main()
