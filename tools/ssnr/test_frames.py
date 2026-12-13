import struct
import unittest

from frames import client_frame, scsi_reply, scsi_request, sense, split_frames


class FrameTests(unittest.TestCase):
    def test_client_frame_header(self):
        f = client_frame(0x11, b'\x01' * 352, bytes(6))
        self.assertEqual(len(f), 384)
        self.assertEqual(f[:8], struct.pack('>I', 384) + b'ssNR')
        self.assertEqual(f[8:12], struct.pack('>I', 0x11))

    def test_client_frame_places_mac_and_extra(self):
        f = client_frame(1, b'', bytes.fromhex('0a0b0c0d0e0f'), extra=bytes([192, 0, 2, 2]))
        self.assertEqual(f[16:22], bytes.fromhex('0a0b0c0d0e0f'))
        self.assertEqual(f[24:28], bytes([192, 0, 2, 2]))

    def test_split_frames_handles_partial_and_joined(self):
        a, b = client_frame(1, b'x' * 10, bytes(6)), client_frame(1, b'y', bytes(6))
        buf = bytearray(a + b[:5])
        self.assertEqual(split_frames(buf), [a])
        self.assertEqual(bytes(buf), b[:5])
        buf += b[5:]
        self.assertEqual(split_frames(buf), [b])
        self.assertEqual(buf, b'')

    def test_split_frames_rejects_garbage(self):
        with self.assertRaises(ValueError):
            split_frames(bytearray(b'\x00\x00\x00\x20XXXX' + bytes(24)))

    def test_scsi_request_layout(self):
        body = scsi_request(bytes.fromhex('d40000005000'), 0, b'\x07' * 80)
        self.assertEqual(struct.unpack('>III', body[:12]), (6, 0, 80))
        self.assertEqual(body[16:22], bytes.fromhex('d40000005000'))
        self.assertEqual(body[22:32], bytes(10))
        self.assertEqual(body[32:], b'\x07' * 80)

    def test_scsi_reply_status_and_data(self):
        frame = struct.pack('>I', 48) + b'ssNR' + struct.pack('>II', 0, 2) + bytes(24) + b'DATAdata'
        self.assertEqual(scsi_reply(frame), (2, b'DATAdata'))

    def test_sense_end_of_page(self):
        key, asc, ascq, eom, info = sense(bytes.fromhex('f00060002e57440a00000000000000000000'))
        self.assertTrue(eom)
        self.assertEqual(info, 0x002E5744)

    def test_sense_feeder_empty(self):
        key, asc, ascq, eom, _ = sense(bytes.fromhex('f00003000000000a00000000800300000000'))
        self.assertEqual((key, asc, ascq, eom), (3, 0x80, 0x03, False))


if __name__ == '__main__':
    unittest.main()
