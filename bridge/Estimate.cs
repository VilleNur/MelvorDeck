using System.Text.Json;
using System.Text.Json.Serialization;

namespace MelvorDeck;

internal record Reading(
    string State,
    string Skill = "",
    string Resource = "",
    double? Seconds = null,
    string LevelSkill = "",
    int? Target = null,
    double? LevelSeconds = null);

internal record WineReading(
    string Item,
    double? Seconds,
    int Stock,
    double PerDay);

internal record FarmingReading(
    bool Attention,
    int ReadyCount,
    double? NextSeconds = null,
    string NextCrop = "",
    int EmptyCount = 0,
    IReadOnlyList<CropReading>? Crops = null);

/// <summary>All plots of one type with the same crop: how many are ready, and when the next one is.
/// Without a crop name, the empty plots of the type.</summary>
internal record CropReading(string Type, string Crop, int Ready = 0, double? Seconds = null, int Empty = 0);

/// <summary>A farm plot that has been bought. Crop is null when nothing is planted.</summary>
internal record PlotReading(string? Crop, bool Ready, double? Seconds, bool HarvestsItself, bool NoHarvest, string Type = "");

internal record RanchingReading(
    bool Attention,
    int PetsNeeded,
    int LowMaintenanceCount,
    double? MinMaintenance = null,
    int HungryCount = 0,
    int SickCount = 0,
    string FoodItem = "",
    double? FoodSeconds = null,
    int FoodStock = 0,
    double FoodPerHour = 0,
    int AutoBuyCount = 0,
    double ReplacementCostPerHour = 0,
    double? NextRebuySeconds = null,
    double? NextRebuyCost = null);

internal record MoneyReading(
    string Currency,
    double Balance,
    double IncomePerHour,
    double SpendPerHour,
    double NetPerHour,
    double? Seconds = null);

internal record AstrologyReading(
    string Constellation,
    double Knowledge,
    double MaxKnowledge,
    double? MaxSeconds,
    double? NextNodeSeconds,
    int UnlockedNodes,
    int AvailableNodes,
    int TotalNodes,
    int UnlockableNodes,
    bool IsMaxed);

/// <param name="Skill">With a new item: the skill that made it. Empty when it was found, or when that isn't known.</param>
internal record NoticeReading(
    long Id,
    string Kind,
    string Title,
    string Detail,
    string Skill,
    long At,
    double? Chance = null);

internal record DrainItem(
    string Name,
    double Seconds,
    bool? Potion = null,
    bool? Optional = null);

/// <summary>Where the player told the game to stop. Seconds is null while it isn't known yet how fast that comes.</summary>
internal record LimitReading(string Name, double? Seconds = null);

internal record Payload(
    Reading Reading,
    WineReading? Wine = null,
    FarmingReading? Farming = null,
    RanchingReading? Ranching = null,
    MoneyReading? Money = null,
    AstrologyReading? Astrology = null,
    IReadOnlyList<NoticeReading>? Notices = null,
    IReadOnlyList<DrainItem>? ActiveDrains = null,
    double? OfflineMax = null,
    LimitReading? Limit = null);

internal sealed class Estimate(double duration)
{
    private string resource = "";
    private double? seconds, levelSeconds;
    private string skill = "";
    private int? target;
    private bool capped;
    private readonly List<DrainItem> drains = new();

    /// <summary>A potion goes in the list only: the activity goes on without it. So it does without what is optional.</summary>
    public void Spend(string name, double stock, double change, bool potion = false, bool optional = false)
    {
        if (change >= 0 || stock < 0 || duration <= 0) return;
        double eta = stock * duration / -change;
        if (!double.IsFinite(eta)) return;
        drains.Add(new DrainItem(name, eta, potion ? true : null, optional ? true : null));
        if (potion) return;
        if (seconds <= eta) return;
        resource = name;
        seconds = eta;
    }

    /// <summary>The soonest materials and the soonest potions, up to max of each.</summary>
    public IReadOnlyList<DrainItem>? Drains(int max = 4)
    {
        if (drains.Count == 0 || max <= 0) return null;
        return drains
            .OrderBy(d => d.Seconds)
            .ThenBy(d => d.Name, StringComparer.Ordinal)
            .DistinctBy(d => d.Name) // two items may share a name: the first to run out counts
            .GroupBy(d => d.Potion)
            .SelectMany(kind => kind.Take(max))
            .OrderBy(d => d.Seconds)
            .ToArray();
    }

    public void Train(string name, int level, bool atCap, double remaining, double gained)
    {
        if (atCap) { capped = true; return; }
        if (target == null) { target = level + 1; skill = name; }
        if (gained <= 0 || remaining <= 0 || duration <= 0) return;
        double eta = remaining * duration / gained;
        if (!double.IsFinite(eta) || levelSeconds <= eta) return;
        target = level + 1;
        skill = name;
        levelSeconds = eta;
    }

    public Reading Result(string activity) => new("active", activity, resource, seconds,
        skill, target ?? (capped ? 0 : null), levelSeconds);
}

/// <summary>The income from the activity. After a change of activity it takes a while to know, and until
/// then the one before is used, because no income at all would look like running out of money.</summary>
internal sealed class IncomeMemory<T> where T : notnull
{
    private const double SteadySeconds = 45; // the shortest tab of the game's tracker is a minute long
    private const long HoldMs = 180_000;
    private IReadOnlyDictionary<T, double>? _last;
    private long? _since;

    /// <returns>Income per hour, or null while nothing is known.</returns>
    public IReadOnlyDictionary<T, double>? Rates(bool earning, double seconds, IReadOnlyDictionary<T, double> now, long nowMs)
    {
        if (!earning || seconds >= SteadySeconds)
        {
            _last = now;
            _since = nowMs;
            return now;
        }
        _since ??= nowMs;
        return nowMs - _since < HoldMs ? _last : now;
    }

    public void Clear() => (_last, _since) = (null, null);
}

/// <summary>How long until something that goes on in steps is complete, from the steps of the last minutes.</summary>
internal sealed class Pace
{
    private const long WindowMs = 300_000;
    private const long GapMs = 5_000; // the computer slept, or the game caught up
    private const long LearnMs = 60_000;
    private const long EnoughMs = 10_000;
    private const int EnoughSteps = 4;
    // To be believed over a calculated time: chance, such as doubled products, makes fewer steps uneven.
    private const long SureMs = 120_000;
    private const int SureSteps = 20;
    private readonly List<(long At, double Progress)> _steps = [];
    private object? _of;
    private double _progress;
    private long _since, _seen;

    /// <param name="of">What this is about. Another one starts over.</param>
    /// <param name="progress">0 at the start, 1 when complete.</param>
    /// <param name="ahead">The seconds left by the game's own numbers, if those tell. Used from the start, unless the steps clearly differ.</param>
    /// <returns>The seconds left if they are known, and whether they may still become known.</returns>
    public (double? Seconds, bool Learning) Left(object of, double progress, long nowMs, double? ahead = null)
    {
        if (!double.IsFinite(progress)) return (null, false);
        if (!ReferenceEquals(of, _of) || nowMs - _seen > GapMs || nowMs < _seen)
        {
            (_of, _since, _progress) = (of, nowMs, progress);
            _steps.Clear();
        }
        _seen = nowMs;
        if (progress >= 1) return (0, false);
        if (progress < _progress) _steps.Clear(); // such as products sold
        else if (progress > _progress) _steps.Add((nowMs, progress));
        _progress = progress;
        if (ahead is { } a && !double.IsFinite(a)) ahead = null;
        int keep = ahead == null ? EnoughSteps : SureSteps;
        while (_steps.Count > keep && nowMs - _steps[0].At > WindowMs) _steps.RemoveAt(0);

        if (_steps.Count < keep || _steps[^1].At - _steps[0].At < (ahead == null ? EnoughMs : SureMs))
            return (ahead, ahead == null && nowMs - _since < LearnMs);
        var (first, last) = (_steps[0], _steps[^1]);
        double took = (last.At - first.At) / 1000.0;
        // Between two steps the time goes on, but not past the next one.
        double since = Math.Min((nowMs - last.At) / 1000.0, took / (_steps.Count - 1));
        double left = Math.Max(0, (1 - last.Progress) * took / (last.Progress - first.Progress) - since);
        return (ahead is { } told && Math.Abs(left - told) <= Math.Max(30, told / 4) ? told : left, false);
    }

    public void Clear()
    {
        _of = null;
        _steps.Clear();
    }
}

/// <param name="Each">What one action costs.</param>
/// <param name="Of">The item or currency itself.</param>
internal record Need(string Name, double Stock, double Each, object? Of = null);

/// <summary>The game's reason for stopping, short enough for a key.</summary>
internal static class StopReason
{
    /// <param name="lacking">What there wasn't enough of. Empty: of nothing, null: not known.</param>
    public static string Short(string told, string? lacking)
    {
        if (!string.IsNullOrEmpty(lacking)) return $"Out of {lacking}";
        // The game says the same when the product doesn't fit in the bank.
        if (told.StartsWith("Lack of resources", StringComparison.OrdinalIgnoreCase)) return lacking == null ? "Lack of resources" : "No bank space";
        const string before = " due to no ", after = " left in Bank";
        int from = told.IndexOf(before, StringComparison.Ordinal), to = told.IndexOf(after, StringComparison.Ordinal);
        return from >= 0 && to > from + before.Length ? $"Out of {told[(from + before.Length)..to].Trim()}" : told;
    }
}

/// <summary>How long a number of actions takes, by the game's own numbers.</summary>
internal static class Ahead
{
    /// <param name="progress">0 at the start, 1 when complete.</param>
    /// <param name="gain">How much of that one action brings on average.</param>
    /// <returns>The actions still needed, or null if they bring nothing.</returns>
    public static double? Actions(double progress, double? gain) =>
        gain is > 0 && double.IsFinite(gain.Value) && double.IsFinite(progress) ? Math.Max(1, Math.Ceiling((1 - progress) / gain.Value - 1e-6)) : null;

    /// <param name="paid">The part of the cost that an action takes on average.</param>
    /// <param name="chance">Luck decides too, so a small lack says nothing yet.</param>
    /// <param name="warned">It was said already: that stays until there really is enough.</param>
    /// <returns>The name of what runs out first, if that is before all the actions are done.</returns>
    public static string? Lacks(IEnumerable<Need> needs, double actions, double paid, bool chance, bool warned) =>
        needs.Where(n => n.Each > 0 && n.Each * paid * actions > n.Stock * (chance && !warned ? 1.05 : 1) + 1e-6)
            .MinBy(n => n.Stock / n.Each)?.Name;

    /// <param name="stepsLeft">Steps left of the action that is going on, each as long as the others.</param>
    /// <param name="skip">The chance that a step takes the next one with it.</param>
    /// <param name="elapsed">Seconds since the current step began.</param>
    public static double Crafting(double actions, int stepsLeft, int steps, double skip, double stepSeconds, double elapsed) =>
        Math.Max(0, (Rounds(stepsLeft, skip) + (actions - 1) * Rounds(steps, skip)) * stepSeconds - elapsed);

    /// <summary>A brew is prepared once and then bottled one by one. Each bottle counts.</summary>
    /// <param name="setupLeft">Seconds of preparing that the current brew had left when its stage began.</param>
    public static double Brewing(double bottles, int bottlesLeft, int perBrew, double setupLeft, double setup, double bottleSeconds, double elapsed)
    {
        double brews = Math.Ceiling(Math.Max(0, bottles - bottlesLeft) / Math.Max(1, perBrew));
        return Math.Max(0, setupLeft + brews * setup + bottles * bottleSeconds - elapsed);
    }

    // The last step never takes another one with it.
    private static double Rounds(int steps, double skip)
    {
        skip = Math.Clamp(skip, 0, 1);
        double before = 0, rounds = 1;
        for (int i = 2; i <= steps; i++) (before, rounds) = (rounds, 1 + (1 - skip) * rounds + skip * before);
        return rounds;
    }
}

internal static class Calculators
{
    /// <summary>What needs the player: crops to harvest by hand, the next of those, and empty plots.</summary>
    public static FarmingReading? Farming(IEnumerable<PlotReading> plots)
    {
        int count = 0, ready = 0, empty = 0;
        PlotReading? next = null;
        var crops = new List<CropReading>();
        foreach (var p in plots)
        {
            count++;
            bool wait = p is { Crop: not null, HarvestsItself: false, NoHarvest: false, Seconds: >= 0 };
            if (p.Ready) ready++;
            else if (p.Crop == null) empty++;
            else if (!wait) continue;
            else if (!(next?.Seconds <= p.Seconds)) next = p;

            string name = p.Crop ?? "";
            int i = crops.FindIndex(c => c.Type == p.Type && c.Crop == name);
            if (i < 0)
            {
                i = crops.Count;
                crops.Add(new(p.Type, name));
            }
            var crop = crops[i];
            crops[i] = p.Ready ? crop with { Ready = crop.Ready + 1 }
                : p.Crop == null ? crop with { Empty = crop.Empty + 1 }
                : crop.Seconds <= p.Seconds ? crop
                : crop with { Seconds = p.Seconds };
        }
        return count == 0 ? null : new FarmingReading(ready > 0, ready, next?.Seconds, next?.Crop ?? "", empty, crops);
    }

    public static WineReading? Wine(IEnumerable<(string Name, int Stock, double PerDay)> items)
    {
        WineReading? best = null;
        foreach (var (name, stock, perDay) in items)
        {
            if (perDay <= 0 || !double.IsFinite(perDay)) continue;
            int clampedStock = Math.Max(0, stock);
            double eta = clampedStock * 86400.0 / perDay;
            if (!double.IsFinite(eta)) continue;
            if (best == null || eta < (best.Seconds ?? double.MaxValue))
                best = new WineReading(name, eta, clampedStock, perDay);
        }
        return best;
    }

    public static (string Item, double? Seconds, int Stock, double PerHour) RanchingFood(
        IEnumerable<(string Name, int Stock, double PerHour)> foods)
    {
        string bestItem = "";
        double? bestSeconds = null;
        int bestStock = 0;
        double bestPerHour = 0;
        foreach (var (name, stock, perHour) in foods)
        {
            if (perHour <= 0 || !double.IsFinite(perHour)) continue;
            int clampedStock = Math.Max(0, stock);
            double eta = clampedStock * 3600.0 / perHour;
            if (!double.IsFinite(eta)) continue;
            if (bestSeconds == null || eta < bestSeconds.Value)
            {
                bestItem = name;
                bestSeconds = eta;
                bestStock = clampedStock;
                bestPerHour = perHour;
            }
        }
        return (bestItem, bestSeconds, bestStock, bestPerHour);
    }

    public static MoneyReading? Money(
        IEnumerable<(string Currency, double Balance, double IncomePerHour, double SpendPerHour, double? NextRebuySeconds, double? NextRebuyCost)> currencies)
    {
        MoneyReading? best = null;
        foreach (var (currency, balance, incomePerHour, spendPerHour, nextRebuySeconds, nextRebuyCost) in currencies)
        {
            if (spendPerHour <= 0 || !double.IsFinite(spendPerHour)) continue;
            double safeBalance = Math.Max(0, balance);
            double safeIncome = double.IsFinite(incomePerHour) ? incomePerHour : 0;
            double net = safeIncome - spendPerHour;
            double? eta = null;
            if (net < 0)
            {
                double steadyEta = safeBalance * 3600.0 / -net;
                if (double.IsFinite(steadyEta)) eta = steadyEta;
            }
            if (nextRebuySeconds is >= 0 && nextRebuyCost is > 0)
            {
                double projectedAtRebuy = safeBalance + safeIncome * (nextRebuySeconds.Value / 3600.0);
                if (projectedAtRebuy < nextRebuyCost.Value)
                {
                    eta = eta == null ? nextRebuySeconds.Value : Math.Min(eta.Value, nextRebuySeconds.Value);
                }
            }
            var candidate = new MoneyReading(currency, safeBalance, safeIncome, spendPerHour, net, eta);
            if (best == null)
            {
                best = candidate;
                continue;
            }
            bool candDrains = candidate.Seconds.HasValue;
            bool bestDrains = best.Seconds.HasValue;
            if (candDrains && (!bestDrains || candidate.Seconds!.Value < best.Seconds!.Value))
                best = candidate;
            else if (!candDrains && !bestDrains && candidate.SpendPerHour > best.SpendPerHour)
                best = candidate;
        }
        return best;
    }

    public static AstrologyReading? Astrology(
        string constellation,
        double knowledge,
        IReadOnlyList<int> unlockThresholds,
        double knowledgePerAction,
        double intervalMs,
        int unlockedMinor,
        int availableMinor,
        int totalMinor,
        int unlockedMajor,
        int availableMajor,
        int totalMajor)
    {
        int minorTarget = Math.Min(totalMinor, unlockThresholds.Count);
        if (minorTarget <= 0) return null;
        double safeKnowledge = Math.Max(0, double.IsFinite(knowledge) ? knowledge : 0);
        double maxKnowledge = unlockThresholds[minorTarget - 1];
        bool isMaxed = safeKnowledge >= maxKnowledge;

        double ratePerSec = (knowledgePerAction > 0 && intervalMs > 0 && double.IsFinite(knowledgePerAction) && double.IsFinite(intervalMs))
            ? knowledgePerAction / (intervalMs / 1000.0)
            : 0;

        double? maxSeconds = isMaxed
            ? 0.0
            : (ratePerSec > 0 ? Math.Max(0, maxKnowledge - safeKnowledge) / ratePerSec : null);

        double? nextNodeSeconds = null;
        if (!isMaxed && ratePerSec > 0)
        {
            int nextIdx = Math.Clamp(availableMinor, 0, minorTarget - 1);
            while (nextIdx < minorTarget && unlockThresholds[nextIdx] <= safeKnowledge) nextIdx++;
            if (nextIdx < minorTarget)
            {
                nextNodeSeconds = Math.Max(0, unlockThresholds[nextIdx] - safeKnowledge) / ratePerSec;
            }
        }

        int unlockableMinor = Math.Clamp(availableMinor - unlockedMinor, 0, Math.Max(0, totalMinor - unlockedMinor));
        int unlockableMajor = Math.Clamp(availableMajor - unlockedMajor, 0, Math.Max(0, totalMajor - unlockedMajor));

        return new AstrologyReading(
            Constellation: constellation,
            Knowledge: safeKnowledge,
            MaxKnowledge: maxKnowledge,
            MaxSeconds: maxSeconds,
            NextNodeSeconds: nextNodeSeconds,
            UnlockedNodes: unlockedMinor + unlockedMajor,
            AvailableNodes: Math.Min(availableMinor, totalMinor) + Math.Min(availableMajor, totalMajor),
            TotalNodes: totalMinor + totalMajor,
            UnlockableNodes: unlockableMinor + unlockableMajor,
            IsMaxed: isMaxed);
    }
}

/// <summary>Animals that couldn't be bought again. The game tries only once, so each stays missing until there are
/// more of its kind than there were, or it isn't wanted any more.</summary>
internal sealed class Missing<T> where T : notnull
{
    private readonly Dictionary<T, int> _counts = [];

    public bool Any => _counts.Count > 0;

    public void Add(T animal, int count) => _counts[animal] = count;

    public void Clear() => _counts.Clear();

    /// <param name="count">How many there are now, or null when the animal isn't wanted.</param>
    /// <returns>Whether nothing is missing.</returns>
    public bool Solved(Func<T, int?> count)
    {
        foreach (var (animal, before) in _counts.ToArray())
        {
            if (count(animal) is { } now && now <= before) _counts[animal] = now;
            else _counts.Remove(animal);
        }
        return !Any;
    }
}

internal static class Making
{
    // By the game's own names, which the items' tags use too.
    private static readonly HashSet<string> Skills =
        ["Cooking", "Smithing", "Crafting", "Fletching", "Runecrafting", "Herblore", "Firemaking", "Beastcrafting"];

    /// <summary>The skill that made a new item, or "". Many items can also be found, so what is being done counts too.</summary>
    public static string By(string? doing, IEnumerable<string> productOf) =>
        doing != null && Skills.Contains(doing) && productOf.Contains(doing) ? doing : "";
}

internal sealed class NoticeQueue
{
    private const int MaxNotices = 6;
    private const string Stopped = "stopped";
    private const string Done = "done";
    private static readonly string[] Problems = [Stopped, Done, "bank_full", "rebuy_fail", "short"];
    private readonly object _gate = new();
    private readonly List<NoticeReading> _items = new();
    private readonly Dictionary<string, long> _recentNewItems = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, long> _kindCooldown = new(StringComparer.Ordinal);
    private long _nextId;

    public void Clear()
    {
        lock (_gate)
        {
            _items.Clear();
            _recentNewItems.Clear();
            _kindCooldown.Clear();
        }
    }

    /// <summary>The matter is over. If it comes back, it is news at once.</summary>
    public void Clear(string kind)
    {
        lock (_gate)
        {
            _items.RemoveAll(n => n.Kind == kind);
            _kindCooldown.Remove(kind);
        }
    }

    /// <summary>The player did something with this item, so its banner has been seen.</summary>
    public void Handled(string item)
    {
        lock (_gate) _items.RemoveAll(n => n.Kind is "new_item" or "rare_drop" && n.Detail == item);
    }

    public void Push(string kind, string title, string detail, string skill, long nowMs, long cooldownMs = 0, double? chance = null, bool replace = false)
    {
        lock (_gate)
        {
            if (cooldownMs > 0 && _kindCooldown.TryGetValue(kind, out var lastMs) && nowMs - lastMs < cooldownMs)
                return;
            if (kind == "rare_drop" && _recentNewItems.TryGetValue(detail, out var newAt) && nowMs - newAt < 2500)
                return;
            if (kind == "new_item")
                _recentNewItems[detail] = nowMs;

            _kindCooldown[kind] = nowMs;
            // A lasting problem keeps one place, so that it can't push a pet out of the list.
            if (replace) _items.RemoveAll(n => n.Kind == kind);
            _items.Add(new NoticeReading(++_nextId, kind, title, detail, skill, nowMs, chance));
            if (_items.Count > MaxNotices) // the oldest goes, but rather news than a problem
                _items.RemoveAt(Math.Max(0, _items.FindIndex(n => !Problems.Contains(n.Kind))));
        }
    }

    public IReadOnlyList<NoticeReading>? Snapshot(long nowMs, long maxAgeMs = 3_600_000)
    {
        lock (_gate)
        {
            // That nothing is being done stays true, however long ago it began.
            _items.RemoveAll(n => n.Kind is not (Stopped or Done) && nowMs - n.At > maxAgeMs);
            return _items.Count > 0 ? _items.ToArray() : null;
        }
    }
}

internal static class Snapshot
{
    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull
    };

    // One writer, any number of readers. No save files, user IDs, network or inbound commands.
    public static void Publish(string dir, Reading reading) => Publish(dir, new Payload(reading));

    public static void Publish(string dir, Payload payload)
    {
        if (!OperatingSystem.IsLinux()) throw new PlatformNotSupportedException();
        var path = Path.Combine(dir, "melvor-deck-v1.json");
        var temp = Path.Combine(dir, Path.GetRandomFileName());
        var bytes = JsonSerializer.SerializeToUtf8Bytes(new
        {
            version = 1,
            at = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(),
            reading = payload.Reading,
            wine = payload.Wine,
            farming = payload.Farming,
            ranching = payload.Ranching,
            money = payload.Money,
            astrology = payload.Astrology,
            notices = payload.Notices,
            activeDrains = payload.ActiveDrains,
            offlineMax = payload.OfflineMax,
            limit = payload.Limit
        }, JsonOptions);
        using (var stream = new FileStream(temp, new FileStreamOptions
        {
            Mode = FileMode.CreateNew,
            Access = FileAccess.Write,
            UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite
        }))
        {
            try { stream.Write(bytes); stream.Flush(); File.Move(temp, path, true); }
            finally { File.Delete(temp); }
        }
    }
}
