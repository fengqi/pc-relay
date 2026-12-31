using System.Reflection;
using Microsoft.Win32;
using QRCoder;

namespace PCRelayWindows;

internal sealed class TrayAppContext : ApplicationContext
{
    private readonly SynchronizationContext _uiContext;
    private readonly NotifyIcon _trayIcon;
    private readonly ToolStripMenuItem _bleStatusItem;
    private readonly ToolStripMenuItem _relayStatusItem;
    private readonly ToolStripMenuItem _bleToggleItem;
    private readonly ToolStripMenuItem _relayToggleItem;

    private readonly NotificationDeduplicator _deduplicator = new();
    private readonly BlePeripheralService _bleService;
    private readonly RelayClient _relayClient;
    private AppConfig _config;

    public TrayAppContext()
    {
        _uiContext = SynchronizationContext.Current ?? new WindowsFormsSynchronizationContext();
        _config = AppConfig.LoadOrCreate();

        _bleStatusItem = new ToolStripMenuItem("BLE: 初始化中...") { Enabled = false };
        _relayStatusItem = new ToolStripMenuItem("Relay: 初始化中...") { Enabled = false };

        _bleToggleItem = new ToolStripMenuItem("启用蓝牙接收 (BLE)", null, (_, _) => ToggleBle())
        {
            Checked = _config.BleEnabled
        };
        _relayToggleItem = new ToolStripMenuItem("启用中转接收 (Relay)", null, (_, _) => ToggleRelay())
        {
            Checked = _config.RelayEnabled
        };

        var menu = new ContextMenuStrip();
        menu.Items.Add(_bleStatusItem);
        menu.Items.Add(_relayStatusItem);
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add(_bleToggleItem);
        menu.Items.Add(_relayToggleItem);
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add(new ToolStripMenuItem("显示配对二维码...", null, (_, _) => ShowPairingQrDialog()));
        menu.Items.Add(new ToolStripMenuItem("复制配对码 (pcrelay://...)", null, (_, _) => CopyPairingUri()));
        menu.Items.Add(new ToolStripMenuItem("导入配对码...", null, (_, _) => ImportPairingUri()));
        menu.Items.Add(new ToolStripMenuItem("配置 Relay 地址与令牌...", null, (_, _) => ConfigureRelay()));
        menu.Items.Add(new ToolStripMenuItem("重新生成配对密钥...", null, (_, _) => RegenerateCredentials()));
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add(new ToolStripMenuItem("发送测试通知", null, (_, _) => ShowToast("PC Relay", "通知通道正常", "这是一条本地测试通知", "测试")));
        menu.Items.Add(new ToolStripMenuItem("退出 PC Relay", null, (_, _) => ExitThread()));

        _trayIcon = new NotifyIcon
        {
            Icon = LoadTrayIcon(),
            Text = "PC Relay",
            ContextMenuStrip = menu,
            Visible = true
        };

        _bleService = new BlePeripheralService(
            envelope => HandleEnvelope(envelope, "BLE"),
            status => PostToUi(() => _bleStatusItem.Text = $"BLE: {status}")
        );
        _relayClient = new RelayClient(
            envelope => HandleEnvelope(envelope, "Relay"),
            status => PostToUi(() => _relayStatusItem.Text = $"Relay: {status}")
        );

        SystemEvents.PowerModeChanged += OnPowerModeChanged;
        ApplyTransportConfig();
    }

    private void ApplyTransportConfig()
    {
        _bleToggleItem.Checked = _config.BleEnabled;
        _relayToggleItem.Checked = _config.RelayEnabled;

        if (_config.BleEnabled)
        {
            _ = _bleService.StartAsync(_config.DeviceName);
        }
        else
        {
            _bleService.Stop();
        }

        if (_config.RelayEnabled)
        {
            _relayClient.Start(_config);
        }
        else
        {
            _relayClient.Stop();
        }
    }

    private void HandleEnvelope(byte[] envelope, string source)
    {
        var key = _config.E2eeKeyBytes;
        if (key == null)
        {
            return;
        }
        var payload = EnvelopeCrypto.Decrypt(envelope, key);
        if (payload == null || !_deduplicator.ShouldAccept(payload.Id))
        {
            return;
        }

        PostToUi(() => ShowToast(payload.AppName, payload.Title, payload.Text, source));
    }

    private void ShowToast(string appName, string title, string text, string source)
    {
        var trimmedApp = appName.Trim();
        var trimmedTitle = title.Trim();
        string header;
        if (string.IsNullOrEmpty(trimmedApp))
        {
            header = trimmedTitle;
        }
        else if (string.IsNullOrEmpty(trimmedTitle) || string.Equals(trimmedApp, trimmedTitle, StringComparison.OrdinalIgnoreCase))
        {
            header = trimmedApp;
        }
        else
        {
            header = $"{trimmedApp} · {trimmedTitle}";
        }
        var tipTitle = $"{header} [{source}]";
        if (tipTitle.Length > 63)
        {
            tipTitle = tipTitle[..63];
        }
        var body = string.IsNullOrWhiteSpace(text) ? "(空通知)" : text;
        if (body.Length > 255)
        {
            body = body[..255];
        }
        _trayIcon.ShowBalloonTip(5000, tipTitle, body, ToolTipIcon.None);
    }

    private void ToggleBle()
    {
        _config.BleEnabled = !_config.BleEnabled;
        _config.Save();
        ApplyTransportConfig();
    }

    private void ToggleRelay()
    {
        _config.RelayEnabled = !_config.RelayEnabled;
        _config.Save();
        ApplyTransportConfig();
    }

    private void ShowPairingQrDialog()
    {
        var uri = _config.BuildPairingUri();
        using var generator = new QRCodeGenerator();
        using var qrData = generator.CreateQrCode(uri, QRCodeGenerator.ECCLevel.M);
        using var qrCode = new PngByteQRCode(qrData);
        var pngBytes = qrCode.GetGraphic(8);
        using var ms = new MemoryStream(pngBytes);
        using var qrBitmap = new Bitmap(ms);

        using var form = new Form
        {
            Text = "配对二维码 - PC Relay",
            Width = 340,
            Height = 405,
            FormBorderStyle = FormBorderStyle.FixedDialog,
            StartPosition = FormStartPosition.CenterScreen,
            MaximizeBox = false,
            MinimizeBox = false
        };

        var hint = new Label
        {
            Left = 18,
            Top = 14,
            Width = 290,
            Height = 36,
            Text = "在 Android 端点击「扫码导入配对码」扫描下方二维码，即可导入密钥与 Relay 配置。"
        };
        var picture = new PictureBox
        {
            Left = 36,
            Top = 58,
            Width = 250,
            Height = 250,
            SizeMode = PictureBoxSizeMode.Zoom,
            Image = (Bitmap)qrBitmap.Clone()
        };
        var copyBtn = new Button { Text = "复制配对码", Left = 92, Top = 322, Width = 100 };
        copyBtn.Click += (_, _) => CopyPairingUri();
        var closeBtn = new Button { Text = "关闭", Left = 202, Top = 322, Width = 84, DialogResult = DialogResult.OK };

        form.Controls.AddRange([hint, picture, copyBtn, closeBtn]);
        form.AcceptButton = closeBtn;
        form.FormClosed += (_, _) => picture.Image?.Dispose();
        form.ShowDialog();
    }

    private void CopyPairingUri()
    {
        Clipboard.SetText(_config.BuildPairingUri());
        ShowToast("PC Relay", "配对码已复制", "可直接粘贴到 Android 或其他电脑导入", "本地");
    }

    private void ImportPairingUri()
    {
        var input = PromptSingleInput("导入配对码", "粘贴 pcrelay://v1?... 配对串：", "");
        if (input == null)
        {
            return;
        }
        if (_config.ApplyPairingUri(input))
        {
            _config.Save();
            ApplyTransportConfig();
        }
        else
        {
            MessageBox.Show("配对码格式无效，请检查是否以 pcrelay://v1? 开头。", "PC Relay", MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }
    }

    private void ConfigureRelay()
    {
        using var form = new Form
        {
            Text = "配置 Relay 服务",
            Width = 420,
            Height = 190,
            FormBorderStyle = FormBorderStyle.FixedDialog,
            StartPosition = FormStartPosition.CenterScreen,
            MaximizeBox = false,
            MinimizeBox = false
        };

        var urlLabel = new Label { Left = 14, Top = 16, Width = 380, Text = "Relay 地址（如 https://relay.example.com，留空仅用蓝牙）：" };
        var urlBox = new TextBox { Left = 14, Top = 38, Width = 375, Text = _config.RelayUrl };
        var tokenLabel = new Label { Left = 14, Top = 70, Width = 380, Text = "Bearer Token（可选）：" };
        var tokenBox = new TextBox { Left = 14, Top = 92, Width = 375, Text = _config.RelayToken };
        var okBtn = new Button { Text = "保存", Left = 225, Top = 122, Width = 75, DialogResult = DialogResult.OK };
        var cancelBtn = new Button { Text = "取消", Left = 314, Top = 122, Width = 75, DialogResult = DialogResult.Cancel };

        form.Controls.AddRange([urlLabel, urlBox, tokenLabel, tokenBox, okBtn, cancelBtn]);
        form.AcceptButton = okBtn;
        form.CancelButton = cancelBtn;

        if (form.ShowDialog() == DialogResult.OK)
        {
            _config.RelayUrl = urlBox.Text.Trim();
            _config.RelayToken = tokenBox.Text.Trim();
            _config.Save();
            ApplyTransportConfig();
        }
    }

    private void RegenerateCredentials()
    {
        var confirm = MessageBox.Show(
            "重新生成后，手机端和其他电脑需要重新导入新配对码才能解密通知，确定继续？",
            "重新生成配对密钥",
            MessageBoxButtons.YesNo,
            MessageBoxIcon.Question
        );
        if (confirm != DialogResult.Yes)
        {
            return;
        }

        var oldRelay = _config.RelayUrl;
        var oldToken = _config.RelayToken;
        var oldBle = _config.BleEnabled;
        var oldRelayEnabled = _config.RelayEnabled;
        _config = AppConfig.GenerateDefault();
        _config.RelayUrl = oldRelay;
        _config.RelayToken = oldToken;
        _config.BleEnabled = oldBle;
        _config.RelayEnabled = oldRelayEnabled;
        _config.Save();
        ApplyTransportConfig();
    }

    private void OnPowerModeChanged(object? sender, PowerModeChangedEventArgs e)
    {
        if (e.Mode != PowerModes.Resume)
        {
            return;
        }
        PostToUi(() =>
        {
            _ = _bleService.RestartIfRunningAsync(_config.DeviceName);
            _relayClient.ReconnectIfRunning();
        });
    }

    private void PostToUi(Action action)
    {
        _uiContext.Post(_ => action(), null);
    }

    private static string? PromptSingleInput(string title, string prompt, string initialValue)
    {
        using var form = new Form
        {
            Text = title,
            Width = 440,
            Height = 145,
            FormBorderStyle = FormBorderStyle.FixedDialog,
            StartPosition = FormStartPosition.CenterScreen,
            MaximizeBox = false,
            MinimizeBox = false
        };
        var label = new Label { Left = 14, Top = 14, Width = 400, Text = prompt };
        var box = new TextBox { Left = 14, Top = 38, Width = 396, Text = initialValue };
        var okBtn = new Button { Text = "确定", Left = 248, Top = 72, Width = 75, DialogResult = DialogResult.OK };
        var cancelBtn = new Button { Text = "取消", Left = 335, Top = 72, Width = 75, DialogResult = DialogResult.Cancel };

        form.Controls.AddRange([label, box, okBtn, cancelBtn]);
        form.AcceptButton = okBtn;
        form.CancelButton = cancelBtn;

        return form.ShowDialog() == DialogResult.OK ? box.Text : null;
    }

    private static Icon LoadTrayIcon()
    {
        var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("PCRelayWindows.Assets.TrayIcon.ico");
        if (stream != null)
        {
            using (stream)
            {
                return new Icon(stream);
            }
        }
        return SystemIcons.Information;
    }

    protected override void ExitThreadCore()
    {
        SystemEvents.PowerModeChanged -= OnPowerModeChanged;
        _bleService.Dispose();
        _relayClient.Dispose();
        _trayIcon.Visible = false;
        _trayIcon.Dispose();
        base.ExitThreadCore();
    }
}
