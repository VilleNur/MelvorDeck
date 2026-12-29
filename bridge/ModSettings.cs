using System.Text.Json;

namespace MelvorDeck;

/// <summary>Bridge-level settings stored in mods/MelvorDeck/settings.json.
/// Display views, warning thresholds, and notification filters live per key/dial in OpenDeck.</summary>
internal sealed class ModSettings
{
    private static readonly JsonSerializerOptions JsonOptions = new() { WriteIndented = true };

    public bool Enabled { get; set; } = true;
    public int IntervalMs { get; set; } = 1000;
    public string SmoothingMode { get; set; } = "auto"; // "auto" | "selected"

    public bool UseAutoLongestWindow => !string.Equals(SmoothingMode, "selected", StringComparison.OrdinalIgnoreCase);

    public int ClampedIntervalMs => IntervalMs switch
    {
        <= 1500 => 1000,
        <= 2500 => 2000,
        _ => 3000
    };

    public static ModSettings Load(string path, Action<string> log)
    {
        try
        {
            if (!File.Exists(path)) return new ModSettings();
            var loaded = JsonSerializer.Deserialize<ModSettings>(File.ReadAllBytes(path));
            return loaded ?? new ModSettings();
        }
        catch (Exception ex)
        {
            log($"Can't read the settings, using the usual ones: {Faults.Describe(ex)}");
            return new ModSettings();
        }
    }

    public void Save(string path, Action<string> log)
    {
        try
        {
            var dir = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            var temp = path + ".tmp";
            File.WriteAllBytes(temp, JsonSerializer.SerializeToUtf8Bytes(this, JsonOptions));
            File.Move(temp, path, overwrite: true);
        }
        catch (Exception ex) { log($"Can't save the settings: {Faults.Describe(ex)}"); }
    }

    public void ResetDefaults()
    {
        Enabled = true;
        IntervalMs = 1000;
        SmoothingMode = "auto";
    }
}
