using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Web;

namespace PCRelayWindows;

internal static class ProtocolConstants
{
    public static readonly Guid BleServiceUuid = Guid.Parse("7C5A0001-9E4B-4F3A-B2D1-8E6F1A2B3C4D");
    public static readonly Guid BleWriteCharUuid = Guid.Parse("7C5A0002-9E4B-4F3A-B2D1-8E6F1A2B3C4D");
    public static readonly Guid BleStatusCharUuid = Guid.Parse("7C5A0003-9E4B-4F3A-B2D1-8E6F1A2B3C4D");
}

internal sealed class AppConfig
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        WriteIndented = true,
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase
    };

    public string ChannelId { get; set; } = "";
    public string E2eeKeyBase64Url { get; set; } = "";
    public string RelayUrl { get; set; } = "";
    public string RelayToken { get; set; } = "";
    public string DeviceName { get; set; } = Environment.MachineName;
    public bool BleEnabled { get; set; } = true;
    public bool RelayEnabled { get; set; } = true;

    [JsonIgnore]
    public byte[]? E2eeKeyBytes => Base64UrlDecode(E2eeKeyBase64Url);

    public static AppConfig GenerateDefault()
    {
        var channelBytes = RandomNumberGenerator.GetBytes(16);
        var keyBytes = RandomNumberGenerator.GetBytes(32);
        return new AppConfig
        {
            ChannelId = Convert.ToHexString(channelBytes).ToLowerInvariant(),
            E2eeKeyBase64Url = Base64UrlEncode(keyBytes),
            RelayUrl = "",
            RelayToken = "",
            DeviceName = string.IsNullOrWhiteSpace(Environment.MachineName) ? "WindowsPC" : Environment.MachineName,
            BleEnabled = true,
            RelayEnabled = true
        };
    }

    public string BuildPairingUri()
    {
        var query = new List<string>
        {
            $"channel={Uri.EscapeDataString(ChannelId)}",
            $"key={Uri.EscapeDataString(E2eeKeyBase64Url)}"
        };
        if (!string.IsNullOrWhiteSpace(RelayUrl))
        {
            query.Add($"relay={Uri.EscapeDataString(RelayUrl.Trim())}");
        }
        if (!string.IsNullOrWhiteSpace(RelayToken))
        {
            query.Add($"token={Uri.EscapeDataString(RelayToken.Trim())}");
        }
        return $"pcrelay://v1?{string.Join("&", query)}";
    }

    public bool ApplyPairingUri(string raw)
    {
        if (!Uri.TryCreate(raw.Trim(), UriKind.Absolute, out var uri))
        {
            return false;
        }
        if (!string.Equals(uri.Scheme, "pcrelay", StringComparison.OrdinalIgnoreCase) ||
            !string.Equals(uri.Host, "v1", StringComparison.OrdinalIgnoreCase))
        {
            return false;
        }

        var parsed = HttpUtility.ParseQueryString(uri.Query);
        var channel = parsed["channel"] ?? "";
        var key = parsed["key"] ?? "";
        var keyBytes = Base64UrlDecode(key);
        if (channel.Length < 16 || keyBytes == null || keyBytes.Length != 32)
        {
            return false;
        }

        ChannelId = channel;
        E2eeKeyBase64Url = key;
        if (parsed["relay"] is string relay)
        {
            RelayUrl = relay.Trim();
        }
        if (parsed["token"] is string token)
        {
            RelayToken = token.Trim();
        }
        return true;
    }

    public static string ConfigPath()
    {
        var appData = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        return Path.Combine(appData, "PCRelay", "config.json");
    }

    public static AppConfig LoadOrCreate()
    {
        var path = ConfigPath();
        try
        {
            if (File.Exists(path))
            {
                var json = File.ReadAllText(path);
                var cfg = JsonSerializer.Deserialize<AppConfig>(json, JsonOptions);
                if (cfg != null && cfg.E2eeKeyBytes is { Length: 32 } && cfg.ChannelId.Length >= 16)
                {
                    return cfg;
                }
            }
        }
        catch
        {
            // Fall through to regenerate config if file is corrupted.
        }

        var fresh = GenerateDefault();
        fresh.Save();
        return fresh;
    }

    public void Save()
    {
        var path = ConfigPath();
        var dir = Path.GetDirectoryName(path);
        if (!string.IsNullOrEmpty(dir))
        {
            Directory.CreateDirectory(dir);
        }
        var json = JsonSerializer.Serialize(this, JsonOptions);
        File.WriteAllText(path, json);
    }

    private static string Base64UrlEncode(byte[] data)
    {
        return Convert.ToBase64String(data)
            .Replace('+', '-')
            .Replace('/', '_')
            .TrimEnd('=');
    }

    private static byte[]? Base64UrlDecode(string input)
    {
        if (string.IsNullOrWhiteSpace(input))
        {
            return null;
        }
        var normalized = input.Replace('-', '+').Replace('_', '/');
        var mod = normalized.Length % 4;
        if (mod > 0)
        {
            normalized += new string('=', 4 - mod);
        }
        try
        {
            return Convert.FromBase64String(normalized);
        }
        catch
        {
            return null;
        }
    }
}
