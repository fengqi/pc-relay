using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace PCRelayWindows;

internal sealed class NotificationPayload
{
    [JsonPropertyName("v")]
    public int Version { get; set; }

    [JsonPropertyName("id")]
    public string Id { get; set; } = "";

    [JsonPropertyName("ts")]
    public long TimestampMs { get; set; }

    [JsonPropertyName("pkg")]
    public string PackageName { get; set; } = "";

    [JsonPropertyName("app")]
    public string AppName { get; set; } = "";

    [JsonPropertyName("title")]
    public string Title { get; set; } = "";

    [JsonPropertyName("text")]
    public string Text { get; set; } = "";

    [JsonPropertyName("sub_text")]
    public string? SubText { get; set; }

    [JsonPropertyName("device")]
    public string? Device { get; set; }
}

internal static class EnvelopeCrypto
{
    private const byte ProtocolVersion = 0x01;
    private const int NonceSize = 12;
    private const int TagSize = 16;
    private const int MinLength = 1 + NonceSize + TagSize;

    /// <summary>
    /// Decrypts [version(1) || nonce(12) || ciphertext || tag(16)] using AES-256-GCM.
    /// </summary>
    public static NotificationPayload? Decrypt(ReadOnlySpan<byte> envelope, ReadOnlySpan<byte> key)
    {
        if (envelope.Length < MinLength || envelope[0] != ProtocolVersion || key.Length != 32)
        {
            return null;
        }

        var nonce = envelope.Slice(1, NonceSize);
        var ciphertextLength = envelope.Length - MinLength;
        var ciphertext = envelope.Slice(1 + NonceSize, ciphertextLength);
        var tag = envelope.Slice(envelope.Length - TagSize, TagSize);
        var plaintext = new byte[ciphertextLength];

        try
        {
            using var aes = new AesGcm(key, TagSize);
            aes.Decrypt(nonce, ciphertext, tag, plaintext);
            var json = Encoding.UTF8.GetString(plaintext);
            return JsonSerializer.Deserialize<NotificationPayload>(json);
        }
        catch
        {
            return null;
        }
    }
}

internal sealed class NotificationDeduplicator
{
    private readonly object _gate = new();
    private readonly int _capacity;
    private readonly Queue<string> _order = new();
    private readonly HashSet<string> _seen = new(StringComparer.Ordinal);

    public NotificationDeduplicator(int capacity = 256)
    {
        _capacity = capacity;
    }

    public bool ShouldAccept(string id)
    {
        if (string.IsNullOrWhiteSpace(id))
        {
            return false;
        }

        lock (_gate)
        {
            if (!_seen.Add(id))
            {
                return false;
            }
            _order.Enqueue(id);
            while (_order.Count > _capacity)
            {
                var evicted = _order.Dequeue();
                _seen.Remove(evicted);
            }
            return true;
        }
    }
}
