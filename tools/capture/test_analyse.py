import json
import os
import struct
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..', 'ssnr'))
sys.path.insert(0, HERE)

from analyse import analyse  # noqa: E402
from frames import client_frame, scsi_request  # noqa: E402
from test_pcap import HOST, SCANNER, ether, ipv4, pcapng, tcp  # noqa: E402

MAC = bytes.fromhex('020000000001')
HOST_ID = bytes.fromhex('1122334455667788')
JPEG = b'\xff\xd8\xff\xe0' + b'J' * 50 + b'\xff\xd9'


def reply(status=0, data=b''):
    return struct.pack('>I', 40 + len(data)) + b'ssNR' + struct.pack('>II', 0, status) + bytes(24) + data


def greeting():
    return struct.pack('>I', 16) + b'ssNR' + bytes(8)


def conn(port, requests, replies, ident):
    to_s = b''.join(requests)
    from_s = greeting() + b''.join(replies)
    return [
        ether(ipv4(HOST, SCANNER, 6, tcp(port, 53218 if port > 50100 else 53219, 1, to_s), ident)),
        ether(ipv4(SCANNER, HOST, 6, tcp(53218 if port > 50100 else 53219, port, 1, from_s), ident + 1)),
    ]


def scsi(cdb, in_len=0, out=b''):
    return client_frame(1, scsi_request(cdb, in_len, out), MAC, extra=HOST)


class AnalyseTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        reg = bytearray(352)
        reg[0:4] = bytes.fromhex('01001e00')
        reg[18:20] = struct.pack('>H', 55265)
        reg[76:84] = HOST_ID
        e9 = bytes.fromhex('012c012c000028d0000045a405') + bytes(19)
        d4 = bytes(80)
        frames = conn(50001, [client_frame(0x11, bytes(reg), MAC)], [reply()], 10)
        frames += conn(50200, [
            scsi(bytes.fromhex('d50000010808'), 8, bytes(8)),
            scsi(bytes.fromhex('e9000000000000200000'), 0, e9),
            scsi(bytes.fromhex('d40000005000'), 0, d4),
            scsi(bytes.fromhex('e00000000000')),
            scsi(bytes.fromhex('280000020000300000000000'), 0x300000),
            scsi(bytes.fromhex('d60000000000')),
        ], [reply(data=bytes(8)), reply(), reply(), reply(), reply(2, b'\x00\x00' + JPEG), reply()], 20)
        path = os.path.join(self.dir, 'scan.pcapng')
        with open(path, 'wb') as f:
            f.write(pcapng(frames))
        self.identity = os.path.join(self.dir, 'identity.json')
        self.report = analyse(path, self.dir, self.identity, scanner=SCANNER)
        self.e9 = e9

    def test_identity_holds_host_id_mac_and_blocks(self):
        with open(self.identity) as f:
            ident = json.load(f)
        self.assertEqual(ident['host_id'], HOST_ID.hex())
        self.assertEqual(ident['host_mac'], MAC.hex())
        self.assertEqual(ident['host_port'], 55265)
        self.assertEqual(ident['scans'][0]['e9'], self.e9.hex())

    def test_front_side_image_written_without_chunk_prefix(self):
        with open(os.path.join(self.dir, 'scan1-side00.jpg'), 'rb') as f:
            self.assertEqual(f.read(), JPEG)

    def test_scan_without_button_counts_as_pc_trigger(self):
        self.assertEqual(self.report['scans'][0]['trigger'], 'pc')

    def test_report_holds_no_host_id(self):
        self.assertNotIn(HOST_ID.hex(), json.dumps(self.report))


if __name__ == '__main__':
    unittest.main()
