import asyncio
import itertools
import struct
import sys

frame = struct.Struct("!QQ")


async def main():
    loop = asyncio.get_running_loop()
    source = asyncio.StreamReader()
    await loop.connect_read_pipe(lambda: asyncio.StreamReaderProtocol(source), sys.stdin)
    transport, protocol = await loop.connect_write_pipe(asyncio.streams.FlowControlMixin, sys.stdout)
    sink = asyncio.StreamWriter(transport, protocol, None, loop)
    clients = {}
    ids = itertools.count(1)

    async def forward(reader, writer):
        key = next(ids)
        clients[key] = writer
        try:
            while data := await reader.read(65536):
                sink.write(frame.pack(key, len(data)) + data)
                await sink.drain()
        except ConnectionError:
            pass
        finally:
            clients.pop(key)
            writer.close()
            sink.write(frame.pack(key, 0))

    async with await asyncio.start_server(forward, "127.0.0.1", 0) as server:
        sink.write(struct.pack("!H", server.sockets[0].getsockname()[1]))
        while True:
            try:
                key, size = frame.unpack(await source.readexactly(frame.size))
                data = await source.readexactly(size)
            except asyncio.IncompleteReadError:
                return
            client = clients.get(key)
            if not client:
                continue
            if not data:
                client.close()
                continue
            try:
                client.write(data)
                await client.drain()
            except ConnectionError:
                client.close()


asyncio.run(main())
