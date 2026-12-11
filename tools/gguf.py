"""Reads the header of a GGUF file on Hugging Face without downloading the file.

The header lists every tensor with its name, shape, data type and offset. The
size of a tensor is the distance to the next tensor in the file. Only the
header is fetched, with HTTP range requests through `curl`.

GGUF layout (versions 2 and 3):
  magic "GGUF", version u32, tensor count u64, metadata count u64,
  metadata entries, tensor entries, padding to `general.alignment`, tensor data.
"""
import struct
import subprocess

CHUNK = 4 * 2**20
STRING, ARRAY = 8, 9
# `struct` format of each fixed-size metadata value type, by GGUF type id.
UNPACK = {0: "<B", 1: "<b", 2: "<H", 3: "<h", 4: "<I", 5: "<i", 6: "<f", 7: "<?", 10: "<Q", 11: "<q", 12: "<d"}
# Byte size of each of these types.
FIXED = {kind: struct.calcsize(fmt) for kind, fmt in UNPACK.items()}


class GgufError(Exception):
    """Raised when a file is not a readable GGUF file."""


class RemoteFile:
    """Reads byte ranges of a file at a URL, in cached chunks."""

    def __init__(self, url):
        self.url = url
        self.pos = 0
        self.chunks = {}

    def _chunk(self, index):
        """Returns chunk `index` of the file, fetching it on first use."""
        if index not in self.chunks:
            start = index * CHUNK
            result = subprocess.run(
                ["curl", "-s", "-f", "-L", "-m", "180", "-r", f"{start}-{start + CHUNK - 1}", self.url],
                capture_output=True,
            )
            if result.returncode != 0:
                raise GgufError(f"cannot read {self.url} (curl exit {result.returncode})")
            self.chunks[index] = result.stdout
        return self.chunks[index]

    def read(self, size):
        """Returns the next `size` bytes and advances the position."""
        out = bytearray()
        while len(out) < size:
            chunk = self._chunk(self.pos // CHUNK)
            offset = self.pos % CHUNK
            part = chunk[offset:offset + size - len(out)]
            if not part:
                raise GgufError("unexpected end of file")
            out += part
            self.pos += len(part)
        return bytes(out)

    def skip(self, size):
        """Advances the position by `size` bytes without fetching them."""
        self.pos += size

    def unpack(self, fmt):
        """Reads one value in `struct` format `fmt`."""
        return struct.unpack(fmt, self.read(struct.calcsize(fmt)))[0]

    def string(self):
        """Reads a GGUF string: a u64 length followed by UTF-8 bytes."""
        length = self.unpack("<Q")
        if length > 64 * 2**20:
            raise GgufError("string length is not plausible")
        return self.read(length).decode("utf-8", "replace")


def _value(f, kind):
    """Reads one metadata value. Returns None for arrays, which are skipped."""
    if kind == STRING:
        return f.string()
    if kind in FIXED:
        return f.unpack(UNPACK[kind])
    if kind == ARRAY:
        element, count = f.unpack("<I"), f.unpack("<Q")
        if element in FIXED:
            f.skip(FIXED[element] * count)
        else:
            for _ in range(count):
                _value(f, element)
        return None
    raise GgufError(f"unknown metadata type {kind}")


def read_header(url, file_size):
    """Reads the header of the GGUF file at `url`.

    Args:
        url: Address of the file. It must support HTTP range requests.
        file_size: Size of the whole file in bytes.

    Returns:
        A tuple (metadata, tensors). `metadata` maps each scalar or string
        key to its value. `tensors` is a list of (name, size_in_bytes) in
        file order.

    Raises:
        GgufError: The file cannot be read or is not GGUF version 2 or 3.
    """
    f = RemoteFile(url)
    if f.read(4) != b"GGUF":
        raise GgufError("not a GGUF file")
    version = f.unpack("<I")
    if version not in (2, 3):
        raise GgufError(f"unsupported GGUF version {version}")
    tensor_count, kv_count = f.unpack("<Q"), f.unpack("<Q")
    if tensor_count > 10**6 or kv_count > 10**6:
        raise GgufError("counts are not plausible")
    metadata = {}
    for _ in range(kv_count):
        key = f.string()
        value = _value(f, f.unpack("<I"))
        if value is not None:
            metadata[key] = value
    infos = []
    for _ in range(tensor_count):
        name = f.string()
        dims = f.unpack("<I")
        f.skip(8 * dims + 4)  # shape (u64 each) and data type (u32)
        infos.append((name, f.unpack("<Q")))
    alignment = metadata.get("general.alignment", 32)
    data_start = -(-f.pos // alignment) * alignment
    infos.sort(key=lambda info: info[1])
    ends = [offset for _, offset in infos[1:]] + [file_size - data_start]
    tensors = [(name, end - offset) for (name, offset), end in zip(infos, ends)]
    return metadata, tensors
