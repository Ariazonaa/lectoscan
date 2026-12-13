"""ssNR framing of the ScanSnap Wi-Fi protocol (control 53219 and scan 53218). Big endian throughout."""
import struct

MAGIC = b'ssNR'
CLIENT_HEADER = 32
SERVER_HEADER = 16
MAX_FRAME = 1 << 26


def client_frame(command: int, body: bytes, host_mac: bytes, extra: bytes = b'\0' * 4) -> bytes:
    """32-byte client header followed by body."""
    if len(host_mac) != 6 or len(extra) != 4:
        raise ValueError('host_mac needs 6 bytes, extra 4 bytes')
    header = struct.pack('>I4sII6sH4sI', CLIENT_HEADER + len(body), MAGIC, command, 0, host_mac, 0, extra, 0)
    return header + body


def split_frames(buf: bytearray) -> list[bytes]:
    """Remove every complete frame from buf and return them; an incomplete tail stays in buf."""
    out = []
    while len(buf) >= 8:
        length = struct.unpack('>I', buf[:4])[0]
        if buf[4:8] != MAGIC or length < SERVER_HEADER or length > MAX_FRAME:
            raise ValueError(f'not an ssNR frame: {bytes(buf[:8]).hex()}')
        if len(buf) < length:
            break
        out.append(bytes(buf[:length]))
        del buf[:length]
    return out


def scsi_request(cdb: bytes, in_len: int, out: bytes = b'') -> bytes:
    """Body of a scan-channel request (command 1)."""
    if not 0 < len(cdb) <= 16:
        raise ValueError('CDB must be 1..16 bytes')
    return struct.pack('>III4s16s', len(cdb), in_len, len(out), bytes(4), cdb.ljust(16, b'\0')) + out


def scsi_reply(frame: bytes) -> tuple[int, bytes]:
    """SCSI status from bytes 12-15 and the data after the 40-byte reply header."""
    return struct.unpack('>I', frame[12:16])[0], frame[40:]


def sense(data: bytes) -> tuple[int, int, int, bool, int]:
    """Fixed-format sense data: key, ASC, ASCQ, end-of-medium bit, information field."""
    if len(data) < 14:
        raise ValueError('sense data too short')
    return data[2] & 0x0F, data[12], data[13], bool(data[2] & 0x40), struct.unpack('>I', data[3:7])[0]
