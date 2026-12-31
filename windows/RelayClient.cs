using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace PCRelayWindows;

internal sealed class RelayClient : IDisposable
{
    private sealed class RelayEventDto
    {
        [JsonPropertyName("id")]
        public string Id { get; set; } = "";

        [JsonPropertyName("envelope")]
        public string Envelope { get; set; } = "";
    }

    private readonly HttpClient _httpClient = new()
    {
        Timeout = Timeout.InfiniteTimeSpan
    };
    private readonly Action<byte[]> _onEnvelope;
    private readonly Action<string> _onStatusChange;

    private CancellationTokenSource? _cts;
    private AppConfig? _lastConfig;

    public RelayClient(Action<byte[]> onEnvelope, Action<string> onStatusChange)
    {
        _onEnvelope = onEnvelope;
        _onStatusChange = onStatusChange;
    }

    public void Start(AppConfig config)
    {
        StopInternal();
        _lastConfig = config;

        if (!config.RelayEnabled)
        {
            _onStatusChange("已关闭");
            return;
        }
        if (string.IsNullOrWhiteSpace(config.RelayUrl))
        {
            _onStatusChange("未配置地址");
            return;
        }

        _cts = new CancellationTokenSource();
        var token = _cts.Token;
        _ = Task.Run(() => RunLoopAsync(config, token), token);
    }

    public void Stop()
    {
        StopInternal();
        _onStatusChange("已关闭");
    }

    public void ReconnectIfRunning()
    {
        if (_lastConfig is { RelayEnabled: true })
        {
            Start(_lastConfig);
        }
    }

    private void StopInternal()
    {
        if (_cts != null)
        {
            _cts.Cancel();
            _cts.Dispose();
            _cts = null;
        }
    }

    private async Task RunLoopAsync(AppConfig config, CancellationToken ct)
    {
        var backoffSeconds = 1;
        while (!ct.IsCancellationRequested)
        {
            var baseUrl = config.RelayUrl.Trim().TrimEnd('/');
            var streamUrl = $"{baseUrl}/v1/channels/{Uri.EscapeDataString(config.ChannelId)}/stream?device={Uri.EscapeDataString(config.DeviceName)}";

            try
            {
                using var req = new HttpRequestMessage(HttpMethod.Get, streamUrl);
                req.Headers.Accept.Add(new MediaTypeWithQualityHeaderValue("text/event-stream"));
                if (!string.IsNullOrWhiteSpace(config.RelayToken))
                {
                    req.Headers.Authorization = new AuthenticationHeaderValue("Bearer", config.RelayToken.Trim());
                }

                _onStatusChange("连接中...");
                using var resp = await _httpClient.SendAsync(req, HttpCompletionOption.ResponseHeadersRead, ct);
                if (!resp.IsSuccessStatusCode)
                {
                    _onStatusChange($"HTTP {(int)resp.StatusCode}");
                    await Task.Delay(TimeSpan.FromSeconds(backoffSeconds), ct);
                    backoffSeconds = Math.Min(backoffSeconds * 2, 15);
                    continue;
                }

                backoffSeconds = 1;
                _onStatusChange("已连接");

                await using var stream = await resp.Content.ReadAsStreamAsync(ct);
                using var reader = new StreamReader(stream);

                while (!ct.IsCancellationRequested)
                {
                    var line = await reader.ReadLineAsync(ct);
                    if (line == null)
                    {
                        break;
                    }
                    if (!line.StartsWith("data:", StringComparison.Ordinal))
                    {
                        continue;
                    }

                    var json = line[5..].Trim();
                    var dto = JsonSerializer.Deserialize<RelayEventDto>(json);
                    if (dto == null || string.IsNullOrWhiteSpace(dto.Envelope))
                    {
                        continue;
                    }

                    var envelope = Convert.FromBase64String(dto.Envelope);
                    _onEnvelope(envelope);
                }
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested)
            {
                return;
            }
            catch
            {
                if (ct.IsCancellationRequested)
                {
                    return;
                }
                _onStatusChange($"断开重连中 ({backoffSeconds}s)");
                try
                {
                    await Task.Delay(TimeSpan.FromSeconds(backoffSeconds), ct);
                }
                catch (OperationCanceledException)
                {
                    return;
                }
                backoffSeconds = Math.Min(backoffSeconds * 2, 15);
            }
        }
    }

    public void Dispose()
    {
        StopInternal();
        _httpClient.Dispose();
    }
}
