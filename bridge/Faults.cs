namespace MelvorDeck;

/// <summary>Keeps an error in one part from reaching the others or the game, and logs it once.
/// Read game data only inside the given action: after a game update, a method that uses something
/// that is gone fails before its own first line, so a try inside it would be too late.</summary>
internal sealed class Faults(Action<string> log)
{
    // Banner events can come from the game's background thread.
    private readonly object _gate = new();
    private readonly HashSet<string> _failing = [];

    /// <summary>Something read again and again. Also logs when it works again.</summary>
    public void Part(string name, Action read)
    {
        try { read(); }
        catch (Exception ex) { Failed(name, $"Can't read {name}: {Describe(ex)}"); return; }
        bool recovered;
        lock (_gate) recovered = _failing.Remove(name);
        if (recovered) Log($"Reading {name} works again.");
    }

    /// <summary>One of the game's events. It is raised in the middle of the game's own work, so nothing may get out.</summary>
    public void Event(string name, Action handle)
    {
        try { handle(); }
        catch (Exception ex) { Failed("banners for " + name, $"Can't show banners for {name}: {Describe(ex)}"); }
    }

    /// <summary>For the mod's window: what doesn't work now, or null.</summary>
    public string? Summary()
    {
        string[] failing;
        lock (_gate) failing = [.. _failing.Order(StringComparer.Ordinal)];
        return failing.Length == 0 ? null : $"Can't read: {string.Join(", ", failing)}. {Advice}";
    }

    public const string Advice = "The game may have been updated. Details are in MelvorModLoader.log.";

    private void Failed(string key, string line)
    {
        lock (_gate) if (!_failing.Add(key)) return;
        Log(line);
    }

    private void Log(string line)
    {
        try { log(line); } catch { }
    }

    /// <summary>What broke. The messages of these two name the missing part; others could hold a path.</summary>
    public static string Describe(Exception ex) => ex is MissingMemberException or TypeLoadException
        ? $"{ex.GetType().Name}: {ex.Message}"
        : $"{ex.GetType().Name} in {ex.TargetSite?.Name}";
}
