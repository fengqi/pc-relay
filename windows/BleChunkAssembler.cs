namespace PCRelayWindows;

/// <summary>
/// Reassembles BLE GATT chunks formatted as [msg_seq:2 BE][chunk_idx:1][chunk_cnt:1][payload...].
/// </summary>
internal sealed class BleChunkAssembler
{
    private readonly record struct BufferKey(string PeerId, ushort Seq);

    private sealed class BufferState
    {
        public int TotalChunks { get; init; }
        public Dictionary<int, byte[]> Chunks { get; } = new();
        public DateTime UpdatedAtUtc { get; set; }
    }

    private readonly object _gate = new();
    private readonly Dictionary<BufferKey, BufferState> _buffers = new();
    private static readonly TimeSpan Ttl = TimeSpan.FromSeconds(10);

    public byte[]? Append(string peerId, byte[] frame)
    {
        if (frame.Length < 5)
        {
            return null;
        }

        var seq = (ushort)((frame[0] << 8) | frame[1]);
        var chunkIdx = frame[2];
        var chunkCnt = frame[3];
        if (chunkCnt == 0 || chunkIdx >= chunkCnt)
        {
            return null;
        }

        var payload = new byte[frame.Length - 4];
        Buffer.BlockCopy(frame, 4, payload, 0, payload.Length);

        var now = DateTime.UtcNow;
        lock (_gate)
        {
            PurgeExpiredLocked(now);

            if (chunkCnt == 1)
            {
                return payload;
            }

            var key = new BufferKey(peerId, seq);
            if (!_buffers.TryGetValue(key, out var state) || state.TotalChunks != chunkCnt)
            {
                state = new BufferState { TotalChunks = chunkCnt, UpdatedAtUtc = now };
                _buffers[key] = state;
            }

            state.Chunks[chunkIdx] = payload;
            state.UpdatedAtUtc = now;

            if (state.Chunks.Count < state.TotalChunks)
            {
                return null;
            }

            _buffers.Remove(key);
            var totalLen = 0;
            for (var i = 0; i < state.TotalChunks; i++)
            {
                if (!state.Chunks.TryGetValue(i, out var part))
                {
                    return null;
                }
                totalLen += part.Length;
            }

            var combined = new byte[totalLen];
            var offset = 0;
            for (var i = 0; i < state.TotalChunks; i++)
            {
                var part = state.Chunks[i];
                Buffer.BlockCopy(part, 0, combined, offset, part.Length);
                offset += part.Length;
            }
            return combined;
        }
    }

    private void PurgeExpiredLocked(DateTime nowUtc)
    {
        if (_buffers.Count == 0)
        {
            return;
        }
        List<BufferKey>? expired = null;
        foreach (var kv in _buffers)
        {
            if (nowUtc - kv.Value.UpdatedAtUtc > Ttl)
            {
                expired ??= new List<BufferKey>();
                expired.Add(kv.Key);
            }
        }
        if (expired != null)
        {
            foreach (var key in expired)
            {
                _buffers.Remove(key);
            }
        }
    }
}
