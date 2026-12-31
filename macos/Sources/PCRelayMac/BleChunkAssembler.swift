import Foundation

/// Reassembles BLE GATT chunks formatted as `[msg_seq:2 BE][chunk_idx:1][chunk_cnt:1][payload...]`.
final class BleChunkAssembler: @unchecked Sendable {
    private struct BufferKey: Hashable {
        let peerID: String
        let seq: UInt16
    }

    private struct BufferState {
        let totalChunks: Int
        var chunks: [Int: Data]
        var updatedAt: Date
    }

    private let lock = NSLock()
    private var buffers: [BufferKey: BufferState] = [:]
    private let ttl: TimeInterval = 10.0

    func append(peerID: String, frame: Data) -> Data? {
        guard frame.count >= 5 else { return nil }

        let seq = (UInt16(frame[frame.startIndex]) << 8) | UInt16(frame[frame.startIndex + 1])
        let chunkIdx = Int(frame[frame.startIndex + 2])
        let chunkCnt = Int(frame[frame.startIndex + 3])
        guard chunkCnt > 0, chunkIdx < chunkCnt else { return nil }

        let payload = frame.subdata(in: (frame.startIndex + 4)..<frame.endIndex)
        let now = Date()

        lock.lock()
        defer { lock.unlock() }

        // Purge incomplete frames older than TTL.
        buffers = buffers.filter { now.timeIntervalSince($0.value.updatedAt) <= ttl }

        if chunkCnt == 1 {
            return payload
        }

        let key = BufferKey(peerID: peerID, seq: seq)
        var state = buffers[key] ?? BufferState(totalChunks: chunkCnt, chunks: [:], updatedAt: now)
        if state.totalChunks != chunkCnt {
            state = BufferState(totalChunks: chunkCnt, chunks: [:], updatedAt: now)
        }
        state.chunks[chunkIdx] = payload
        state.updatedAt = now

        if state.chunks.count < state.totalChunks {
            buffers[key] = state
            return nil
        }

        buffers.removeValue(forKey: key)
        var combined = Data()
        for idx in 0..<state.totalChunks {
            guard let part = state.chunks[idx] else { return nil }
            combined.append(part)
        }
        return combined
    }
}
