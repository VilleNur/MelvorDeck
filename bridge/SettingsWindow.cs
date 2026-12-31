using Godot;
using MelvorModLoader;

namespace MelvorDeck;

internal sealed class SettingsWindow
{
    private readonly ModContext _ctx;
    private readonly ModSettings _settings;
    private readonly string _settingsPath;
    private readonly Action _sendTestBanner;
    private readonly Action _onChanged;

    private CanvasLayer? _layer;
    private Label? _statusLabel;
    private Label? _problemLabel;
    private readonly List<Action> _refreshControls = new();

    public bool IsOpen => _layer != null && GodotObject.IsInstanceValid(_layer) && _layer.Visible;

    public SettingsWindow(ModContext ctx, ModSettings settings, string settingsPath, Action sendTestBanner, Action onChanged)
    {
        _ctx = ctx;
        _settings = settings;
        _settingsPath = settingsPath;
        _sendTestBanner = sendTestBanner;
        _onChanged = onChanged;
    }

    public void Toggle()
    {
        if (_layer == null || !GodotObject.IsInstanceValid(_layer))
            Build();
        if (_layer == null) return;
        _layer.Visible = !_layer.Visible;
        if (_layer.Visible)
            RefreshAllControls();
    }

    public void UpdateLiveStatus(string text)
    {
        if (_statusLabel != null && GodotObject.IsInstanceValid(_statusLabel) && IsOpen)
            _statusLabel.Text = text;
    }

    /// <summary>The status, and what doesn't work, if anything.</summary>
    public void UpdateLiveStatus(string text, string? problem)
    {
        UpdateLiveStatus(text);
        if (_problemLabel == null || !GodotObject.IsInstanceValid(_problemLabel) || !IsOpen) return;
        _problemLabel.Text = problem ?? "";
        _problemLabel.Visible = problem != null;
    }

    private void Save()
    {
        _settings.Save(_settingsPath, _ctx.Log);
        _onChanged();
    }

    private void RefreshAllControls()
    {
        foreach (var refresh in _refreshControls) refresh();
    }

    private void Build()
    {
        _refreshControls.Clear();
        _layer = new CanvasLayer { Layer = 112, Visible = false };

        var center = new CenterContainer { MouseFilter = Control.MouseFilterEnum.Ignore };
        center.SetAnchorsPreset(Control.LayoutPreset.FullRect);
        _layer.AddChild(center);

        var panel = new PanelContainer { CustomMinimumSize = new Vector2(430, 0) };
        var frame = new StyleBoxFlat
        {
            BgColor = new Color(0.063f, 0.094f, 0.145f, 0.97f),
            BorderColor = new Color(1.0f, 0.8f, 0.45f, 0.85f)
        };
        frame.SetBorderWidthAll(2);
        frame.SetCornerRadiusAll(10);
        frame.SetContentMarginAll(18);
        panel.AddThemeStyleboxOverride("panel", frame);
        center.AddChild(panel);

        var col = new VBoxContainer();
        col.AddThemeConstantOverride("separation", 10);
        panel.AddChild(col);

        var title = new Label { Text = $"MELVORDECK {typeof(SettingsWindow).Assembly.GetName().Version?.ToString(3)}" };
        title.AddThemeFontSizeOverride("font_size", 18);
        title.AddThemeColorOverride("font_color", new Color(1.0f, 0.8f, 0.45f));
        col.AddChild(title);

        var subtitle = new Label
        {
            Text = "Sends your timers to the Stream Deck. It never changes the game. Choose what to show in OpenDeck.",
            AutowrapMode = TextServer.AutowrapMode.WordSmart
        };
        subtitle.AddThemeFontSizeOverride("font_size", 12);
        subtitle.AddThemeColorOverride("font_color", new Color(0.66f, 0.75f, 0.84f));
        col.AddChild(subtitle);

        _statusLabel = new Label
        {
            Text = "Waiting for the first timers...",
            AutowrapMode = TextServer.AutowrapMode.WordSmart
        };
        _statusLabel.AddThemeFontSizeOverride("font_size", 13);
        _statusLabel.AddThemeColorOverride("font_color", new Color(0.41f, 0.92f, 0.78f));
        col.AddChild(_statusLabel);

        _problemLabel = new Label { AutowrapMode = TextServer.AutowrapMode.WordSmart, Visible = false };
        _problemLabel.AddThemeFontSizeOverride("font_size", 13);
        _problemLabel.AddThemeColorOverride("font_color", new Color(1.0f, 0.65f, 0.34f));
        col.AddChild(_problemLabel);

        col.AddChild(new HSeparator());

        AddToggleRow(
            col,
            "Send timers to the Stream Deck",
            "When off, the Stream Deck acts as if the game was closed.",
            () => _settings.Enabled,
            v => { _settings.Enabled = v; Save(); });

        AddCycleRow(
            col,
            "Timer estimates",
            () => _settings.UseAutoLongestWindow
                ? "Uses all of the current activity. Changes slowly."
                : "Uses the period chosen in the game's tracker. Reacts faster, but jumps more.",
            () => _settings.UseAutoLongestWindow ? "Steady" : "Quick",
            () => { _settings.SmoothingMode = _settings.UseAutoLongestWindow ? "selected" : "auto"; Save(); });

        col.AddChild(new HSeparator());

        var footer = new HBoxContainer();
        footer.AddThemeConstantOverride("separation", 8);
        col.AddChild(footer);

        var testBtn = MakeActionButton("Test banner");
        testBtn.Pressed += () =>
        {
            _sendTestBanner();
            UpdateLiveStatus("Sent a test banner to the Stream Deck.");
        };
        footer.AddChild(testBtn);

        var resetBtn = MakeActionButton("Reset");
        resetBtn.Pressed += () =>
        {
            _settings.ResetDefaults();
            Save();
            RefreshAllControls();
            UpdateLiveStatus("Settings are back to normal.");
        };
        footer.AddChild(resetBtn);

        var spacer = new Control { SizeFlagsHorizontal = Control.SizeFlags.ExpandFill };
        footer.AddChild(spacer);

        var closeBtn = MakeActionButton("Close");
        closeBtn.Pressed += () => { if (_layer != null) _layer.Visible = false; };
        footer.AddChild(closeBtn);

        _ctx.Tree.Root.AddChild(_layer);
    }

    private void AddToggleRow(VBoxContainer parent, string text, string hint, Func<bool> get, Action<bool> set)
    {
        var row = new HBoxContainer();
        row.AddThemeConstantOverride("separation", 8);
        var lbl = new Label { Text = text, SizeFlagsHorizontal = Control.SizeFlags.ExpandFill };
        lbl.AddThemeFontSizeOverride("font_size", 13);
        row.AddChild(lbl);

        var btn = new Button { ToggleMode = true, CustomMinimumSize = new Vector2(100, 30) };
        void Sync()
        {
            bool on = get();
            btn.SetPressedNoSignal(on);
            btn.Text = on ? "ON" : "OFF";
            StyleButton(btn, on);
        }
        btn.Toggled += pressed => { set(pressed); Sync(); };
        Sync();
        _refreshControls.Add(Sync);
        row.AddChild(btn);
        parent.AddChild(row);
        AddHint(parent).Text = hint;
    }

    private void AddCycleRow(VBoxContainer parent, string text, Func<string> hint, Func<string> getLabel, Action cycle)
    {
        var row = new HBoxContainer();
        row.AddThemeConstantOverride("separation", 8);
        var lbl = new Label { Text = text, SizeFlagsHorizontal = Control.SizeFlags.ExpandFill };
        lbl.AddThemeFontSizeOverride("font_size", 13);
        row.AddChild(lbl);

        var btn = new Button { CustomMinimumSize = new Vector2(132, 30) };
        Label? help = null;
        void Sync()
        {
            btn.Text = getLabel();
            if (help != null) help.Text = hint();
            StyleButton(btn, true);
        }
        btn.Pressed += () => { cycle(); Sync(); };
        row.AddChild(btn);
        parent.AddChild(row);
        help = AddHint(parent);
        Sync();
        _refreshControls.Add(Sync);
    }

    /// <summary>Help below a row. The game's tooltips have no background and don't wrap, so they can't be read.</summary>
    private static Label AddHint(VBoxContainer parent)
    {
        var help = new Label { AutowrapMode = TextServer.AutowrapMode.WordSmart };
        help.AddThemeFontSizeOverride("font_size", 12);
        help.AddThemeColorOverride("font_color", new Color(0.66f, 0.75f, 0.84f));
        parent.AddChild(help);
        return help;
    }

    private static Button MakeActionButton(string text)
    {
        var btn = new Button { Text = text, CustomMinimumSize = new Vector2(0, 30) };
        StyleButton(btn, false);
        return btn;
    }

    private static void StyleButton(Button btn, bool active)
    {
        static StyleBoxFlat Box(Color bg, Color border)
        {
            var b = new StyleBoxFlat { BgColor = bg, BorderColor = border };
            b.SetBorderWidthAll(1);
            b.SetCornerRadiusAll(5);
            b.SetContentMarginAll(5);
            return b;
        }
        var normalBg = active ? new Color(0.13f, 0.32f, 0.28f) : new Color(0.15f, 0.19f, 0.27f);
        var hoverBg = active ? new Color(0.17f, 0.40f, 0.35f) : new Color(0.20f, 0.26f, 0.36f);
        var pressBg = active ? new Color(0.10f, 0.25f, 0.22f) : new Color(0.11f, 0.15f, 0.22f);
        var border = active ? new Color(0.41f, 0.92f, 0.78f, 0.85f) : new Color(0.40f, 0.50f, 0.64f, 0.75f);
        btn.AddThemeStyleboxOverride("normal", Box(normalBg, border));
        btn.AddThemeStyleboxOverride("hover", Box(hoverBg, border));
        btn.AddThemeStyleboxOverride("pressed", Box(pressBg, border));
    }
}
