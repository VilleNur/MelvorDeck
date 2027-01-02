// Uses the Melvor Mod Loader API by falorfrozen.
// Strictly read-only: observes game state and events, never modifies saves, inventory, or actions.
using GamesByMalcs.Melvor2;
using GamesByMalcs.Melvor2.Components.Actions;
using GamesByMalcs.Melvor2.Components.Actions.Conditions;
using GamesByMalcs.Melvor2.Components.ActionUntilX;
using GamesByMalcs.Melvor2.Components.ArtisanAction;
using GamesByMalcs.Melvor2.Components.CraftingAction;
using GamesByMalcs.Melvor2.Components.Equipment;
using GamesByMalcs.Melvor2.Components.Experience;
using GamesByMalcs.Melvor2.Components.Inventories;
using GamesByMalcs.Melvor2.Components.SlayerTasks;
using GamesByMalcs.Melvor2.Components.Toolbelt;
using GamesByMalcs.Melvor2.Components.ToolbeltEquipping;
using GamesByMalcs.Melvor2.Components.Trackers;
using GamesByMalcs.Melvor2.Conditions;
using GamesByMalcs.Melvor2.Core;
using GamesByMalcs.Melvor2.Core.TickTimer;
using GamesByMalcs.Melvor2.Data.Currencies;
using GamesByMalcs.Melvor2.Data.Items;
using GamesByMalcs.Melvor2.DataStructures;
using GamesByMalcs.Melvor2.Entities;
using GamesByMalcs.Melvor2.Entities.Astrology;
using GamesByMalcs.Melvor2.Entities.Bank;
using GamesByMalcs.Melvor2.Entities.Combat;
using GamesByMalcs.Melvor2.Entities.Cooking;
using GamesByMalcs.Melvor2.Entities.Cooking.Goals;
using GamesByMalcs.Melvor2.Entities.Farming;
using GamesByMalcs.Melvor2.Entities.Fishing;
using GamesByMalcs.Melvor2.Entities.Herblore;
using GamesByMalcs.Melvor2.Entities.Herblore.Goals;
using GamesByMalcs.Melvor2.Entities.Ranching;
using GamesByMalcs.Melvor2.Entities.Thieving;
using GamesByMalcs.Melvor2.EventLog;
using GamesByMalcs.Melvor2.Goals;
using MelvorModLoader;

namespace MelvorDeck;

public sealed class Mod : IMod
{
    private const int MinStableBuckets = 10;
    private const long RepeatCooldownMs = 600_000;

    private readonly NoticeQueue _notices = new();
    private ModSettings _settings = new();
    private SettingsWindow? _window;
    private Game? _hookedGame;
    private (Game? Of, HashSet<Item> Items) _potions = (null, []);
    private readonly IncomeMemory<Currency> _income = new();
    private readonly Missing<RanchingAnimal> _missing = new();
    private readonly Faults _faults;
    private Action<string> _log = _ => { };
    private readonly List<(string Name, Action Undo)> _hooks = [];
    private readonly Pace _pace = new();
    private object? _hookedLimit; // an IActiveGoal or a Condition
    private string _limitName = "";
    private string? _reached; // the name of a limit that was reached, until the activity has stopped
    private object? _warned; // the limit that the materials were already said not to last for
    private Made? _made; // what was being made at the last look
    private string? _lastAstroConstellation;
    private bool _lastAstroMaxed;

    public Mod() => _faults = new(line => _log(line));

    public void OnLoad(ModContext ctx)
    {
        _log = ctx.Log;
        var runtime = Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR");
        if (runtime == null || !Path.IsPathFullyQualified(runtime) || !Directory.Exists(runtime))
        {
            ctx.Log("XDG_RUNTIME_DIR unavailable. Timer disabled.");
            return;
        }
        var settingsPath = Path.Combine(ctx.Directory, "settings.json");
        _settings = ModSettings.Load(settingsPath, ctx.Log);
        long next = 0;
        _window = new SettingsWindow(
            ctx,
            _settings,
            settingsPath,
            sendTestBanner: () =>
            {
                long nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
                _notices.Push("test", "TEST BANNER", "Connected", "MelvorDeck", nowMs);
                next = 0;
            },
            onChanged: () => next = 0);
        ctx.AddWindow("MelvorDeck", () => { _window.Toggle(); next = 0; });

        bool failed = false;
        ctx.Frame += () =>
        {
            long now = Environment.TickCount64;
            if (now < next) return;
            next = now + 1000;
            if (!_settings.Enabled)
            {
                try { _window?.UpdateLiveStatus("Status: off, nothing is sent to the Stream Deck.", null); } catch { }
                return;
            }
            try
            {
                var payload = Capture();
                Snapshot.Publish(runtime, payload);
                if (_window is { IsOpen: true })
                    _window.UpdateLiveStatus(FormatStatus(payload), _faults.Summary());
                if (failed) ctx.Log("Timer recovered.");
                failed = false;
            }
            catch (Exception ex)
            {
                if (!failed) ctx.Log($"Timer unavailable: {Faults.Describe(ex)}");
                failed = true;
                next = now + 5000;
                try { _window?.UpdateLiveStatus("Status: no timers are sent.", $"Something went wrong. {Faults.Advice}"); } catch { }
            }
        };
        ctx.Log("OpenDeck timer ready.");
    }

    private static string FormatStatus(Payload p)
    {
        var r = p.Reading;
        var parts = new List<string> { string.IsNullOrEmpty(r.Skill) ? $"Now: {r.State}" : r.State == "active" ? $"Now: {r.Skill}" : $"Now: {r.Skill} ({r.State})" };
        if (p.Wine != null) parts.Add($"Wine: {p.Wine.Stock:N0}");
        if (p.Farming != null) parts.Add($"Ready plots: {p.Farming.ReadyCount}");
        if (p.Ranching != null) parts.Add($"Ranch auto-buy: {p.Ranching.AutoBuyCount}");
        if (p.Astrology != null) parts.Add($"Astrology: {p.Astrology.Constellation}");
        return string.Join(" · ", parts);
    }

    private void SyncHooks(Game? game)
    {
        if (game is not { IsSaveLoaded: true })
        {
            UnhookAll();
            return;
        }
        if (ReferenceEquals(_hookedGame, game)) return;

        UnhookAll();
        _hookedGame = game;
        // Each on its own: what a game update takes away costs only its own banners.
        Hook("event log entries", game, HookEventLog);
        Hook("Thieving events", game, HookThieving);
        Hook("Fishing events", game, HookFishing);
        Hook("Slayer task events", game, HookSlayer);
        // Only for taking a new item's banner away: a tap does it too.
        Hook("bank events", game, HookBank);
        Hook("equipment events", game, HookEquipment);
        Hook("toolbelt events", game, HookToolbelts);
    }

    /// <param name="hook">Connects to the game, and returns how to undo that.</param>
    private void Hook(string name, Game game, Func<Game, Action?> hook) => Part(name, () =>
    {
        if (hook(game) is { } undo) _hooks.Add((name, undo));
    });

    private static T? Find<T>(Game game) where T : class => game.Entities.GetAllObjects().OfType<T>().FirstOrDefault();

    private Action? HookEventLog(Game game)
    {
        var log = game.EventLog;
        log.EntryAdded += OnEventLogEntryAdded;
        log.EntryMoved += OnEventLogEntryMoved;
        return () =>
        {
            log.EntryAdded -= OnEventLogEntryAdded;
            log.EntryMoved -= OnEventLogEntryMoved;
        };
    }

    private Action? HookThieving(Game game)
    {
        if (Find<ThievingEntity>(game)?.Action is not { } thieving) return null;
        thieving.ThievingActionPerformed += OnThievingActionPerformed;
        return () => thieving.ThievingActionPerformed -= OnThievingActionPerformed;
    }

    private Action? HookFishing(Game game)
    {
        if (Find<FishingEntity>(game)?.Action is not { } fishing) return null;
        fishing.SpecialItemFished += OnSpecialItemFished;
        return () => fishing.SpecialItemFished -= OnSpecialItemFished;
    }

    private Action? HookSlayer(Game game)
    {
        if (Find<CombatEntity>(game)?.SlayerTasks is not { } slayer) return null;
        slayer.TaskCompleted += OnSlayerTaskCompleted;
        return () => slayer.TaskCompleted -= OnSlayerTaskCompleted;
    }

    private Action? HookBank(Game game)
    {
        if (Find<BankEntity>(game)?.Inventory is not { } bank) return null;
        bank.ItemStackSelected += OnItemSelected;
        bank.StacksChanged += OnBankChanged;
        return () =>
        {
            bank.ItemStackSelected -= OnItemSelected;
            bank.StacksChanged -= OnBankChanged;
        };
    }

    private Action? HookEquipment(Game game)
    {
        if (Find<CombatEntity>(game)?.Equipment is not { } equipment) return null;
        equipment.ItemEquipped += OnItemEquipped;
        return () => equipment.ItemEquipped -= OnItemEquipped;
    }

    private Action? HookToolbelts(Game game)
    {
        var belts = game.Entities.GetAllObjects().OfType<IToolbeltEntity>().Select(e => e.Toolbelt).Where(b => b != null).Distinct().ToList();
        foreach (var belt in belts) belt.ItemEquipped += OnToolEquipped;
        return () =>
        {
            foreach (var belt in belts) belt.ItemEquipped -= OnToolEquipped;
        };
    }

    private void UnhookAll()
    {
        foreach (var (name, undo) in _hooks) Part(name, undo);
        _hooks.Clear();
        _hookedGame = null;
        Part("stop conditions", () => HookLimit(null));
        _reached = null;
        _warned = null;
        _made = null;
        _pace.Clear();
        _potions = (null, []);
        _income.Clear();
        _notices.Clear();
        _missing.Clear();
        _lastAstroConstellation = null;
        _lastAstroMaxed = false;
    }

    // Safe to call from any thread (game event handlers run on background thread during offline calc).
    private bool IsLiveGameplay()
    {
        var g = _hookedGame;
        return g is { IsSaveLoaded: true } && !g.Flags.IsOffline;
    }

    // The game calls the On… methods in the middle of its own work. They only pass on to the one below, see Faults.
    // Each kind of entry on its own, as the game may drop or rename one of them.
    private void OnEventLogEntryAdded(object? sender, ItemAddedEventArgs<IEventLogEntry> e)
    {
        _faults.Event("new items", () => NewItem(e.Item));
        _faults.Event("pets", () => PetFound(e.Item));
        _faults.Event("a full bank", () => BankFull(e.Item, cooldownMs: 30_000));
        _faults.Event("stopped activities", () => Stopped(e.Item));
        _faults.Event("animals that can't be bought", () => RebuyFailed(e.Item, cooldownMs: 30_000));
        _faults.Event("mastery ranks", () => RankUp(e.Item));
    }

    private static long NowMs => DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();

    private void NewItem(IEventLogEntry entry)
    {
        if (!IsLiveGameplay() || entry is not NewItemFoundEventLogEntry found) return;
        string madeWith = "";
        Part("which items you make", () => madeWith = MadeWith(found.Item));
        _notices.Push("new_item", "NEW ITEM!", found.Item.DisplayName.GetPluralText(1), madeWith, NowMs);
    }

    private void PetFound(IEventLogEntry entry)
    {
        if (!IsLiveGameplay() || entry is not PetFoundEventLogEntry pet) return;
        _notices.Push("pet", "PET FOUND!", ExtractPetName(pet.GetPlainDescription().Trim()), "", NowMs);
    }

    private void Stopped(IEventLogEntry entry)
    {
        if (!IsLiveGameplay() || entry is not ActionStoppedWithReasonEventLogEntry stopped) return;
        string skill = stopped.EventTitle.Replace(" Stopped", "").Trim();
        string? lacking = null;
        Part("what ran out", () => lacking = Lacking(skill));
        string reason = StopReason.Short(stopped.GetPlainDescription().Trim(), lacking);
        _notices.Push("stopped", "STOPPED!", reason == "" ? skill : reason, skill, NowMs, replace: true);
    }

    private void RankUp(IEventLogEntry entry)
    {
        if (!IsLiveGameplay() || entry is not MasteryGuildRankUpEventLogEntry rankUp) return;
        string detail = rankUp.GetPlainDescription().Trim().Replace(" achieved.", "", StringComparison.OrdinalIgnoreCase).Trim();
        _notices.Push("mastery", "MASTERY UP!", detail == "" ? "New Rank" : detail, "Mastery", NowMs);
    }

    private string MadeWith(Item item) => Making.By(
        _hookedGame is { } game ? Doing(game)?.Entity.LocalId : null,
        item.BankTags.Where(t => t.IsProduct).Select(t => t.BankTag.LocalId));

    // The game adds a repeat to the entry it has already logged (for 60 hours when an item is lost to a
    // full bank, for an hour when an animal can't be bought) and moves that entry to the top.
    private void OnEventLogEntryMoved(object? sender, ItemMovedEventArgs<IEventLogEntry> e)
    {
        _faults.Event("a full bank", () => BankFull(e.Item, RepeatCooldownMs));
        _faults.Event("animals that can't be bought", () => RebuyFailed(e.Item, RepeatCooldownMs));
    }

    private void BankFull(IEventLogEntry entry, long cooldownMs)
    {
        if (!IsLiveGameplay() || entry is not BankFullItemEventLogEntry) return;
        _notices.Push("bank_full", "BANK FULL!", "Items lost", "Bank", NowMs, cooldownMs, replace: true);
    }

    private void RebuyFailed(IEventLogEntry entry, long cooldownMs)
    {
        if (!IsLiveGameplay() || entry is not RanchingFailedToAutoBuyAnimal failed) return;
        _notices.Push("rebuy_fail", "REBUY FAIL!", "Can't afford", "Ranching", NowMs, cooldownMs, replace: true);
        // The game combines the entries of the same animal.
        if (failed.CombineKey is RanchingAnimal animal && _hookedGame is { } game && Passive<RanchingPassiveComponent>(game) is { } ranching)
            _missing.Add(animal, ranching.GetActiveAnimalCount(animal));
    }

    /// <summary>Take away the banners of problems that are over.</summary>
    private void ClearSolved(Game game)
    {
        Part("whether something is being done", () =>
        {
            if (Doing(game) is { } action)
            {
                _notices.Clear("stopped");
                _notices.Clear("done");
                if (!action.QueueStop) _reached = null;
            }
            else if (_reached is { } name)
            {
                // The materials may have run out with the last one. It is done all the same.
                _notices.Clear("stopped");
                _notices.Push("done", "DONE!", name, "", DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(), replace: true);
                _reached = null;
            }
        });
        // An item is lost when it needs a new slot and there is none.
        Part("bank space", () =>
        {
            if (Passive<FarmingPassiveComponent>(game)?.Inventory is { } bank && bank.StackCount < bank.MaxStacks) _notices.Clear("bank_full");
        });
        Part("bought animals", () =>
        {
            if (_missing.Any && Passive<RanchingPassiveComponent>(game) is { } ranching && _missing.Solved(animal =>
                    ranching.ActiveLand.Values.Any(land => land.ActiveEnclosure?.AutoBuyAnimals.Contains(animal) == true)
                        ? ranching.GetActiveAnimalCount(animal)
                        : null))
                _notices.Clear("rebuy_fail");
        });
    }

    private static ActionComponent? Doing(Game game) => game.ActionManager.ActiveActions.FirstOrDefault(a => a.IsStarted);

    /// <summary>The stop condition that the player set for the activity. The game counts towards it by itself.</summary>
    private LimitReading? CaptureLimit(Game game, long nowMs)
    {
        var action = Doing(game);
        var until = action?.Entity.Components.Values.OfType<ActionUntilXComponent>().FirstOrDefault();
        object? limit = (object?)until?.StopGoal ?? until?.StopCondition;
        HookLimit(limit);
        Part("recipes", () => _made = action != null && Recipe(action) is { } recipe ? new Made(action, recipe.Stats) : null);
        if (action == null || limit == null)
        {
            _notices.Clear("short");
            return null;
        }

        (_limitName, double progress) = limit switch
        {
            // The game would count this in whole levels.
            LevelCondition level => ($"{level.Component.Entity.DisplayName.Text} {level.Level}",
                level.Component.Xp / level.Component.Table.GetXpForLevel(level.Level)),
            Condition condition => (Product(action), condition.ProgressPercent),
            _ => (Product(action), ((IActiveGoal)limit).ProgressPercent),
        };
        double? actions = null, ahead = null;
        Part("the speed towards stop conditions", () =>
        {
            actions = ActionsLeft(action, limit, progress);
            if (actions is { } n) ahead = SecondsFor(action, n);
        });
        Part("materials for stop conditions", () => CheckMaterials(action, limit, progress < 1 ? actions : null, nowMs));
        var (seconds, learning) = _pace.Left(limit, progress, nowMs, ahead);
        return seconds != null || learning ? new(_limitName, seconds) : null;
    }

    // A class, so that the mod still loads if the game no longer has one of these.
    private sealed record Made(ActionComponent Action, ICraftingActionStats Stats);

    /// <summary>The recipe that is being made, and what chance does to it.</summary>
    private readonly record struct Craft(ICraftingActionStats Stats, double Doubling = 0, double Success = 1, double KeptOnFail = 0, bool OtherRewards = false)
    {
        /// <summary>How much of its cost an action takes on average.</summary>
        public double Paid => (1 - Math.Clamp(Stats.PreservationChance.Total.Value, 0, 1)) * (1 - (1 - Success) * Math.Clamp(KeptOnFail, 0, 1));
    }

    private static Craft? Recipe(ActionComponent action) => action switch
    {
        ArtisanActionComponent { CreatingRecipe: { } r } => new(r.Stats, r.Stats.DoublingChance.Total.Value, OtherRewards: r.CurrentRewardMode != null),
        CookingActionComponent { CreatingRecipe: { } r } =>
            new(r.Stats, r.Stats.DoublingChance.Total.Value, Math.Clamp(r.Stats.SuccessChance.Value, 0, 1), r.Stats.PreservationChanceOnFail.Total.Value),
        HerbloreActionComponent { CreatingRecipe: { } r } => new(r.Stats, r.Stats.DoublingChance.Total.Value),
        _ => null
    };

    /// <summary>What an action costs, and how much of that there is.</summary>
    private static IEnumerable<Need> Costs(ActionComponent action, ICraftingActionStats stats) =>
        stats.ItemCost.Values.GroupBy(c => c.Value.Item)
            .Select(c => new Need(c.Key.DisplayName.GetPluralText(1), action.Inventory.GetQuantity(c.Key), c.Sum(x => (double)x.Value.Quantity), c.Key))
            .Concat(stats.CurrencyCost.Values.GroupBy(c => c.Value.Currency)
                .Select(c => new Need(c.Key.DisplayName.Text, action.Wallet.GetQuantity(c.Key), c.Sum(x => (double)x.Value.Quantity), c.Key)));

    /// <summary>What there wasn't enough of for another one. Empty: of nothing, null: not known.</summary>
    private string? Lacking(string skill) =>
        _made is { } made && made.Action.Entity.DisplayName.Text == skill ? Costs(made.Action, made.Stats).FirstOrDefault(n => n.Stock < n.Each)?.Name ?? "" : null;

    /// <summary>Say it once for each stop condition when the materials run out before it. The game takes them at the end of an action.</summary>
    private void CheckMaterials(ActionComponent action, object limit, double? actions, long nowMs)
    {
        // Told to stop at a certain amount left: that one isn't short.
        object? kept = limit switch { MaxItemOwnedCondition rest => rest.Item, MaxCurrencyOwnedCondition rest => rest.Currency, _ => null };
        bool warned = ReferenceEquals(limit, _warned);
        var lacks = actions is { } n && Recipe(action) is { } craft
            ? Ahead.Lacks(Costs(action, craft.Stats).Where(c => !ReferenceEquals(c.Of, kept)), n, craft.Paid, chance: craft.Paid < 1 || craft.Doubling > 0 || craft.Success < 1, warned)
            : null;
        if (lacks == null) _notices.Clear("short");
        else if (!warned && IsLiveGameplay())
        {
            _warned = limit;
            _notices.Push("short", "NOT ENOUGH", lacks, "", nowMs, replace: true);
        }
    }

    /// <summary>How many actions the limit still takes by the game's own numbers, known before anything is finished. Null when they don't tell.</summary>
    private static double? ActionsLeft(ActionComponent action, object limit, double progress)
    {
        if (Recipe(action) is not { } now) return null;
        var stats = now.Stats;
        double success = now.Success;

        // On average, for each action.
        double? Made(Item item) => now.OtherRewards ? null : success * (1 + Math.Clamp(now.Doubling, 0, 1))
            * stats.Products?.Values.Where(p => p.Value.Item == item).Sum(p => p.Value.Quantity * Math.Clamp(p.Value.Chance, 0, 1));
        double Used(Item item) => now.Paid * stats.ItemCost.Values.Where(c => c.Value.Item == item).Sum(c => c.Value.Quantity);
        double Paid(Currency currency) => now.Paid * stats.CurrencyCost.Values.Where(c => c.Value.Currency == currency).Sum(c => c.Value.Quantity);

        double? gain = limit switch
        {
            LevelCondition level => now.OtherRewards || stats.Experience.Component.Value != level.Component
                ? null
                : success * stats.Experience.XpToAdd.Value / level.Component.Table.GetXpForLevel(level.Level),
            ItemOwnedCondition own => Made(own.Item) / ((double)own.Quantity - own.InitialQuantity),
            MaxItemOwnedCondition rest => Used(rest.Item) / ((double)rest.InitialQuantity - rest.Quantity),
            MaxCurrencyOwnedCondition rest => Paid(rest.Currency) / ((double)rest.InitialQuantity - rest.Quantity),
            IActiveGoal goal => goal switch
            {
                ActiveCreateRecipeGoal { Goal.UseOutputQuantity: false } or ActiveCookRecipeGoal { Goal.UseOutputQuantity: false }
                    or ActiveBrewPotionTimesGoal => success,
                ActiveGainItemGoal made => Made(made.Goal.Item),
                ActiveSpendItemGoal spent => Used(spent.Goal.Item),
                ActiveSpendCurrencyGoal spent => Paid(spent.Goal.Currency),
                _ => null
            } / goal.MaxProgress,
            _ => null
        };
        return Ahead.Actions(progress, gain);
    }

    private static double? SecondsFor(ActionComponent action, double actions)
    {
        // The game rounds each wait to its ticks.
        static double Seconds(double ms) => TickTimer.TicksToMS(TickTimer.MSToTicks(ms)) / 1000;
        if (action.ActionTimer is not { } timer || Recipe(action) is not { Stats: var stats }) return null;
        double elapsed = TickTimer.TicksToMS(timer.WaitTicks - timer.TicksLeft) / 1000;
        switch (action)
        {
            case ArtisanActionComponent { CreatingRecipe: { } r }:
                return Ahead.Crafting(actions, r.Health.Current, r.Stats.Steps.Value, r.Stats.SkipStepChance.Total.Value, Seconds(stats.Interval.Value), elapsed);
            case HerbloreActionComponent { CreatingRecipe: { } r }:
                double prepare = Seconds(r.Stats.PreparingInterval.Value), heat = Seconds(r.Stats.HeatingInterval.Value), stir = Seconds(r.Stats.StirringInterval.Value);
                double setupLeft = r.State switch
                {
                    HerbloreRecipeState.Bottling => 0,
                    HerbloreRecipeState.Stirring => stir,
                    HerbloreRecipeState.Heating => heat + stir,
                    _ => prepare + heat + stir
                };
                return Ahead.Brewing(actions, r.BottlesRemaining, r.MaxBottledCount, setupLeft, prepare + heat + stir, Seconds(r.Stats.BottlingInterval.Value), elapsed);
            default:
                return Ahead.Crafting(actions, 1, 1, 0, Seconds(stats.Interval.Value), elapsed);
        }
    }

    private static string Product(ActionComponent action) => action switch
    {
        ArtisanActionComponent artisan => artisan.CreatingRecipe?.DisplayName.Text,
        CookingActionComponent cooking => cooking.CreatingRecipe?.DisplayName.Text,
        HerbloreActionComponent herblore => herblore.CreatingRecipe?.DisplayName.Text,
        _ => null
    } ?? action.Entity.DisplayName.Text;

    private void HookLimit(object? limit)
    {
        if (ReferenceEquals(limit, _hookedLimit)) return;
        var old = _hookedLimit;
        _hookedLimit = limit;
        if (old is IActiveGoal oldGoal) oldGoal.IsCompleteChanged -= OnGoalComplete;
        else if (old is Condition oldCondition) oldCondition.Met -= OnConditionMet;
        if (limit is IActiveGoal goal) goal.IsCompleteChanged += OnGoalComplete;
        else if (limit is Condition condition) condition.Met += OnConditionMet;
    }

    private void OnGoalComplete(object? sender, ValueChangedEventArgs<bool> e) => _faults.Event("reached amounts", () => LimitReached(e.NewValue));

    private void OnConditionMet(object? sender, ConditionMetEventArgs e) => _faults.Event("reached stop conditions", () => LimitReached(e.IsMet));

    // The game stops now, or when it is done with the current one. The banner waits for that, see ClearSolved.
    private void LimitReached(bool reached)
    {
        if (reached && IsLiveGameplay()) _reached = _limitName;
    }

    private static T? Passive<T>(Game game) where T : class => game.PassiveActionManager.PassiveActions.OfType<T>().FirstOrDefault();

    private static string ExtractPetName(string plainDesc)
    {
        const string prefix = "You have located ";
        if (plainDesc.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
        {
            string rest = plainDesc[prefix.Length..].Trim().TrimEnd('!', '.');
            if (!string.IsNullOrEmpty(rest)) return rest;
        }
        return string.IsNullOrEmpty(plainDesc) ? "New Pet" : plainDesc;
    }

    private void OnThievingActionPerformed(object? sender, ThievingActionPerformedEventArgs e) => _faults.Event("Thieving drops", () => Thieved(e));

    private void Thieved(ThievingActionPerformedEventArgs e)
    {
        if (!IsLiveGameplay() || !e.WasSuccessful || e.ItemsGained.Count == 0) return;
        var table = e.ActiveRecipe.Recipe.RareDropTable;
        var rareItems = table.Items;
        if (rareItems.Count == 0) return;
        double rareTableChance = e.ActiveRecipe.Stats.RareLootChance.Value;
        long nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        foreach (var gained in e.ItemsGained)
        {
            if (gained.Quantity <= 0) continue;
            double effectiveChance = 0;
            bool isRare = false;
            foreach (var drop in rareItems)
            {
                if (drop.Item == gained.Item)
                {
                    isRare = true;
                    effectiveChance += rareTableChance * table.GetItemChance(drop);
                }
            }
            // Skip common filler drops in the table (e.g., regular logs); OpenDeck filters further by user threshold.
            if (isRare && effectiveChance > 0 && effectiveChance <= 0.05)
            {
                _notices.Push("rare_drop", "RARE DROP!", gained.Item.DisplayName.GetPluralText(1), "Thieving", nowMs, chance: effectiveChance);
            }
        }
    }

    private void OnSpecialItemFished(object? sender, SpecialItemFishedEventArgs e) => _faults.Event("Fishing catches", () => Fished(e));

    private void Fished(SpecialItemFishedEventArgs e)
    {
        if (!IsLiveGameplay()) return;
        double? chance = null;
        foreach (var node in e.Recipe.Stats.SpecialProductChances.Values)
        {
            if (node.Value.Item == e.SpecialItem.Item)
            {
                chance = node.Value.Chance;
                break;
            }
        }
        if (chance is > 0.05) return;
        long nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        _notices.Push("rare_drop", "RARE CATCH!", e.SpecialItem.Item.DisplayName.GetPluralText(1), "Fishing", nowMs, chance: chance);
    }

    private void OnSlayerTaskCompleted(object? sender, TaskCompletedEventArgs e) => _faults.Event("Slayer tasks", () => SlayerTaskDone(e));

    private void SlayerTaskDone(TaskCompletedEventArgs e)
    {
        if (!IsLiveGameplay()) return;
        long nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        string enemy = e.Enemy?.DisplayName.Text ?? "Task Complete";
        _notices.Push("slayer", "SLAYER DONE", enemy, "Slayer", nowMs);
    }

    private void OnItemSelected(object? sender, ItemStackSelectedEventArgs e) => _faults.Event("selected items", () => Handled(e.ItemStack.Item));

    private void OnBankChanged(object? sender, CollectionChangedEventArgs<IReadonlyItemStack> e) => _faults.Event("moved items", () => Moved(e));

    private void OnItemEquipped(object? sender, ItemEquippedEventArgs e) => _faults.Event("equipped items", () => Handled(e.Item));

    private void OnToolEquipped(object? sender, ToolbeltItemEventArgs e) => _faults.Event("equipped tools", () => Handled(e.Item.Item));

    /// <summary>Only dragging moves a stack: sorting has an action of its own.</summary>
    private void Moved(CollectionChangedEventArgs<IReadonlyItemStack> e)
    {
        if (e.Action != CollectionChangedAction.Move) return;
        foreach (var stack in e.OldItems ?? []) Handled(stack.Item);
    }

    private void Handled(Item item) => _notices.Handled(item.DisplayName.GetPluralText(1));

    /// <summary>A game update can break one kind of reading. The others go on without it.</summary>
    private void Part(string name, Action read) => _faults.Part(name, read);

    private Payload Capture()
    {
        var game = GameAccess.CurrentGame;
        Part("events", () => SyncHooks(game));
        if (game is not { IsSaveLoaded: true }) return new(new("menu"));

        long nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        var active = new Activity(new("unsupported"), Earning: true);
        Part("the activity", () => active = CaptureActive(game));
        LimitReading? limit = null;
        Part("stop conditions", () => limit = CaptureLimit(game, nowMs));
        var income = _income.Rates(active.Earning, active.IncomeSeconds, active.Income ?? [], nowMs);

        WineReading? wine = null;
        FarmingReading? farming = null;
        RanchingReading? ranching = null;
        MoneyReading? money = null;
        AstrologyReading? astrology = null;

        Part("farming", () => farming = CaptureFarming(game));
        Part("wine", () => wine = CaptureWine(game));
        Part("ranching", () => CaptureRanchingAndMoney(game, income, out ranching, out money));
        Part("astrology", () => astrology = CaptureAstrology(game));

        // How long the game makes progress while it is closed.
        double? offlineMax = null;
        Part("the offline limit", () => offlineMax = OfflineMax(game));

        ClearSolved(game);
        if (astrology?.Constellation != _lastAstroConstellation) _notices.Clear("astro_max");
        if (astrology != null)
        {
            if (_lastAstroConstellation == astrology.Constellation && !_lastAstroMaxed && astrology.IsMaxed && !game.Flags.IsOffline && !GameAccess.IsComputingOffline)
            {
                _notices.Push("astro_max", "ASTRO MAXED", astrology.Constellation, "Astrology", nowMs, cooldownMs: 60_000);
            }
            _lastAstroConstellation = astrology.Constellation;
            _lastAstroMaxed = astrology.IsMaxed;
        }
        else
        {
            _lastAstroConstellation = null;
            _lastAstroMaxed = false;
        }

        return new(active.Reading, wine, farming, ranching, money, astrology, _notices.Snapshot(nowMs), active.Drains, offlineMax, limit);
    }

    // On its own, so that Part can catch it if the game no longer has these.
    private static double OfflineMax(Game game) => game.OfflineProgress.Component.MaxOfflineTime / 1000.0;

    /// <param name="Earning">Something is being done, so there may be an income.</param>
    /// <param name="IncomeSeconds">How long the income has been measured.</param>
    private readonly record struct Activity(
        Reading Reading,
        IReadOnlyList<DrainItem>? Drains = null,
        bool Earning = false,
        Dictionary<Currency, double>? Income = null,
        double IncomeSeconds = 0);

    private Activity CaptureActive(Game game)
    {
        var action = Doing(game);
        if (action == null) return new(new("idle"));
        var skill = action.Entity.DisplayName.Text;
        TrackerComponent? tracker = action.Entity switch
        {
            CombatEntity combat => combat.Tracker,
            ITrackedEntity entity => entity.Tracker,
            _ => null
        };
        if (tracker == null) return new(new("unsupported", skill));
        if (tracker.IsPaused) return new(new("paused", skill));
        if (tracker.ActionDescription == null || tracker.Periods.Count == 0) return new(new("waiting", skill), Earning: true);

        var bankWindow = SelectWindow(tracker, isExperience: false, _settings.UseAutoLongestWindow);
        var xpWindow = SelectWindow(tracker, isExperience: true, _settings.UseAutoLongestWindow);
        if (bankWindow == null && xpWindow == null) return new(new("waiting", skill), Earning: true);

        var currencyRatesPerHour = new Dictionary<Currency, double>();
        Part("potions", () => FindPotions(game));

        var bankEst = bankWindow is { } bw ? new Estimate(bw.DurationSec) : new Estimate(0);
        if (bankWindow is { } b)
        {
            var inventory = tracker.TrackedInventories.FirstOrDefault();
            var wallet = tracker.TrackedWallets.FirstOrDefault();
            if (inventory != null)
                foreach (var (item, samples) in b.Period.Items)
                {
                    double net = Sum(samples, b.Start, b.End);
                    if (net >= 0) continue;
                    bool bait = false;
                    Part("bait", () => bait = IsBait(item));
                    bankEst.Spend(item.DisplayName.GetPluralText(1), inventory.GetQuantity(item), net, optional: bait);
                }
            if (wallet != null)
                foreach (var (currency, samples) in b.Period.Currencies)
                {
                    double net = Sum(samples, b.Start, b.End);
                    if (b.DurationSec > 0 && net != 0)
                        currencyRatesPerHour[currency] = net * 3600.0 / b.DurationSec;
                    if (net < 0) bankEst.Spend(currency.DisplayName.Text, wallet.GetQuantity(currency), net);
                }
            foreach (var (item, samples) in b.Period.Equipables)
            {
                double net = Sum(samples, b.Start, b.End);
                if (net >= 0) continue;
                bool putAway = false;
                Part("swapped equipment", () => putAway = tracker.GetEquipableQuantity(item) <= 0 && IsPutAway(action.Entity, item));
                if (!putAway) bankEst.Spend(item.DisplayName.GetPluralText(1), tracker.GetEquipableQuantity(item), net, _potions.Items.Contains(item));
            }
        }

        var xpEst = xpWindow is { } xw ? new Estimate(xw.DurationSec) : new Estimate(0);
        if (xpWindow is { } x)
        {
            foreach (var xp in tracker.TrackedExperience)
            {
                double gain = x.Period.Experience.TryGetValue(xp, out var samples) ? Sum(samples, x.Start, x.End) : 0;
                xpEst.Train(xp.Entity.DisplayName.Text, xp.Level, xp.IsAtLevelCap, xp.XpToNextLevel, gain);
            }
        }

        var br = bankEst.Result(skill);
        var xr = xpEst.Result(skill);
        return new(br with
        {
            LevelSkill = xr.LevelSkill,
            Target = xr.Target,
            LevelSeconds = xr.LevelSeconds
        }, bankEst.Drains(4), Earning: true, currencyRatesPerHour, bankWindow?.DurationSec ?? 0);
    }

    /// <summary>What Herblore can brew. The items themselves aren't marked as potions.</summary>
    private void FindPotions(Game game)
    {
        if (_potions.Of != game)
            _potions = (game, game.Entities.GetAllObjects().OfType<HerbloreEntity>()
                .SelectMany(h => h.Action.ActivePotionGroups.Values)
                .SelectMany(group => group.ActivePotions.Keys)
                .SelectMany(recipe => recipe.Products)
                .Select(product => product.Item)
                .ToHashSet());
    }

    /// <summary>Fishing goes on without bait.</summary>
    private static bool IsBait(Item item) => item.Capabilities.Contains<FishingBaitCapability>();

    /// <summary>Whether nothing waits for equipment that was used but isn't worn now: the weapon has other ammo or needs
    /// none, or something else is in the slot. When it has really run out, its place is empty.</summary>
    private static bool IsPutAway(GameEntity activity, Item item)
    {
        if (activity is CombatEntity { Equipment: { } worn } && item.Capabilities.TryGet<EquipmentCapability>(out var kind))
            return kind.AmmoType is { } ammo
                ? worn.CurrentWeapon?.Weapon?.RequiredAmmoType != ammo || worn.IsAmmoEquipped(ammo)
                : worn.GetSlotsForType(kind.Type).All(slot => !slot.IsEmpty);
        return activity is IToolbeltEntity { Toolbelt: { } belt } && item.Capabilities.Contains<ToolbeltCapability>()
            && belt.GetAvailableSlotsForItem(item).All(slot => slot.Equipped != null);
    }

    private readonly record struct SampleWindow(IReadOnlyTrackerPeriod Period, int Start, int End, double DurationSec);

    private static SampleWindow? SelectWindow(TrackerComponent tracker, bool isExperience, bool useAutoLongest)
    {
        var desc = tracker.ActionDescription;
        if (desc == null || tracker.Periods.Count == 0) return null;
        int selected = Math.Clamp(tracker.SelectedPeriodIndex, 0, tracker.Periods.Count - 1);

        SampleWindow? TryPeriod(int idx)
        {
            var period = tracker.Periods[idx];
            int recorded = isExperience ? period.Experience.RecordedCount : period.Items.RecordedCount;
            if (recorded <= 0) return null;
            var (start, end) = tracker.GetSampleRangeForDescription(desc, period);
            if (start < 0 || end <= start || end > period.SampleCount) return null;
            int minRecordedStart = Math.Max(0, period.SampleCount - recorded);
            if (start < minRecordedStart) start = minRecordedStart;
            if (end <= start) return null;
            double durationSec = (end - start) * period.SamplePeriod / 1000.0;
            if (durationSec <= 0) return null;
            return new SampleWindow(period, start, end, durationSec);
        }

        if (useAutoLongest)
        {
            for (int i = tracker.Periods.Count - 1; i >= selected; i--)
            {
                var w = TryPeriod(i);
                if (w is { } ok && (ok.End - ok.Start) >= MinStableBuckets)
                    return ok;
            }
        }
        if (TryPeriod(selected) is { } sel) return sel;
        for (int i = selected - 1; i >= 0; i--)
        {
            if (TryPeriod(i) is { } fallback) return fallback;
        }
        return null;
    }

    private static AstrologyReading? CaptureAstrology(Game game)
    {
        var astro = game.ActionManager.ActiveActions.OfType<AstrologyActionComponent>().FirstOrDefault(a => a.IsStarted);
        var studied = astro?.StudiedConstellation;
        if (studied == null) return null;
        var data = studied.Constellation;
        return Calculators.Astrology(
            constellation: data.DisplayName.Text,
            knowledge: studied.Knowledge,
            unlockThresholds: data.MinorNodeUnlockKnowledge,
            knowledgePerAction: studied.Stats.Knowledge.Value,
            intervalMs: studied.Stats.Interval.Value,
            unlockedMinor: studied.MinorNodeUnlockCount,
            availableMinor: studied.AvailableMinorNodeCount,
            totalMinor: data.MinorNodes.Count,
            unlockedMajor: studied.MajorNodeUnlockCount,
            availableMajor: studied.AvailableMajorNodeCount,
            totalMajor: data.MajorNodes.Count);
    }

    private static WineReading? CaptureWine(Game game)
    {
        var farming = Passive<FarmingPassiveComponent>(game);
        return farming == null ? null : Calculators.Wine(farming.GetWineUsageEstimate().Select(kv => (
            kv.Key.DisplayName.GetPluralText(1),
            farming.Inventory.GetQuantity(kv.Key),
            kv.Value
        )));
    }

    private static FarmingReading? CaptureFarming(Game game)
    {
        var farming = Passive<FarmingPassiveComponent>(game);
        return farming == null ? null : Calculators.Farming(farming.ActivePlots.Where(p => p.Value.IsPurchased).Select(place =>
        {
            var plot = place.Value;
            var crop = plot.PlantedRecipe;
            return new PlotReading(
                Crop: crop?.Recipe.DisplayName.Text,
                Ready: plot.CanHarvest,
                Seconds: plot.State.Timer is { IsRunning: true } timer ? timer.TicksLeft * Constants.TickInterval / 1000.0 : null,
                // As the game decides it: the crop itself may need something before it can be harvested automatically.
                HarvestsItself: plot.AutoHarvest && (crop?.AutomationRequirements?.AreMet ?? true),
                // Trees and such that only give bonuses.
                NoHarvest: crop?.BonusesWhenGrown != null,
                Type: place.Key.Category.LocalId);
        }));
    }

    private static void CaptureRanchingAndMoney(
        Game game,
        IReadOnlyDictionary<Currency, double>? activeCurrencyPerHour,
        out RanchingReading? ranchingReading,
        out MoneyReading? moneyReading)
    {
        ranchingReading = null;
        moneyReading = null;
        var ranching = Passive<RanchingPassiveComponent>(game);
        if (ranching == null) return;

        bool hasEnclosure = false;
        int lowMaintCount = 0;
        double? minMaint = null;
        int hungryCount = 0;
        int sickCount = 0;
        int autoBuyCount = 0;

        double feedIntervalHours = (ranching.Stats?.FoodConsumptionInterval.Value ?? ranching.BaseFoodConsumptionCooldown) / 3600000.0;
        var foodPerHour = new Dictionary<Item, double>();
        var spendPerHour = new Dictionary<Currency, double>();
        var nextRebuySecByCurrency = new Dictionary<Currency, double>();
        var nextRebuyCostByCurrency = new Dictionary<Currency, double>();
        double totalReplacementCostPerHour = 0;
        double? globalNextRebuySec = null;
        double? globalNextRebuyCost = null;

        foreach (var land in ranching.ActiveLand.Values)
        {
            if (!land.IsPurchased || land.ActiveEnclosure == null) continue;
            hasEnclosure = true;
            var enc = land.ActiveEnclosure;
            if (enc.ActiveAnimals.Count > 0)
            {
                if (minMaint == null || enc.Maintenance < minMaint.Value)
                    minMaint = enc.Maintenance;
                if (enc.Maintenance <= 0.75) lowMaintCount++;
                if (enc.AvgHunger <= 0.75) hungryCount++;
            }

            foreach (var animal in enc.ActiveAnimals)
            {
                if (animal.IsSick) sickCount++;

                if (feedIntervalHours > 0)
                {
                    double preserve = Math.Clamp(animal.Stats.FoodPreservationChance.Total.Value, 0.0, 1.0);
                    // What the game takes at each feeding. Stats.Eats has modifiers that the feeding leaves out.
                    foreach (var iq in animal.Recipe.Eats)
                    {
                        if (iq.Quantity <= 0) continue;
                        double rate = iq.Quantity * (1.0 - preserve) / feedIntervalHours;
                        foodPerHour[iq.Item] = foodPerHour.GetValueOrDefault(iq.Item) + rate;
                    }
                }

                if (enc.AutoBuyAnimals.Contains(animal.Recipe))
                {
                    autoBuyCount++;
                    double lifespanHours = animal.Stats.Interval.Value / 3600000.0;
                    double remainingSec = Math.Max(0, animal.LifespanTicks * 60.0);
                    if (enc.DummyActiveAnimals.TryGetValue(animal.Recipe, out var dummy) && lifespanHours > 0)
                    {
                        foreach (var node in dummy.Stats.CurrencyCost.Values)
                        {
                            var cq = node.Value;
                            if (cq.Quantity <= 0) continue;
                            double rate = cq.Quantity / lifespanHours;
                            spendPerHour[cq.Currency] = spendPerHour.GetValueOrDefault(cq.Currency) + rate;
                            totalReplacementCostPerHour += rate;

                            if (!nextRebuySecByCurrency.TryGetValue(cq.Currency, out var prevSec) || remainingSec < prevSec)
                            {
                                nextRebuySecByCurrency[cq.Currency] = remainingSec;
                                nextRebuyCostByCurrency[cq.Currency] = cq.Quantity;
                            }
                            if (globalNextRebuySec == null || remainingSec < globalNextRebuySec.Value)
                            {
                                globalNextRebuySec = remainingSec;
                                globalNextRebuyCost = cq.Quantity;
                            }
                        }
                    }
                }
            }
        }

        if (!hasEnclosure) return;

        var food = Calculators.RanchingFood(foodPerHour.Select(kv => (
            kv.Key.DisplayName.GetPluralText(1),
            ranching.Inventory.GetQuantity(kv.Key),
            kv.Value
        )));

        ranchingReading = new RanchingReading(
            Attention: ranching.RequiresAttention || sickCount > 0,
            PetsNeeded: ranching.AnimalsWantingPets,
            LowMaintenanceCount: lowMaintCount,
            MinMaintenance: minMaint,
            HungryCount: hungryCount,
            SickCount: sickCount,
            FoodItem: food.Item,
            FoodSeconds: food.Seconds,
            FoodStock: food.Stock,
            FoodPerHour: food.PerHour,
            AutoBuyCount: autoBuyCount,
            ReplacementCostPerHour: totalReplacementCostPerHour,
            NextRebuySeconds: globalNextRebuySec,
            NextRebuyCost: globalNextRebuyCost);

        // While the income isn't known, it would look as if there was none.
        if (spendPerHour.Count > 0 && activeCurrencyPerHour != null)
        {
            moneyReading = Calculators.Money(spendPerHour.Select(kv =>
            {
                double balance = ranching.Wallet.GetQuantity(kv.Key);
                double income = activeCurrencyPerHour.GetValueOrDefault(kv.Key, 0.0);
                double? nextSec = nextRebuySecByCurrency.TryGetValue(kv.Key, out var s) ? s : null;
                double? nextCost = nextRebuyCostByCurrency.TryGetValue(kv.Key, out var c) ? c : null;
                return (kv.Key.DisplayName.Text, balance, income, kv.Value, nextSec, nextCost);
            }));
        }
    }

    private static double Sum<T>(IReadOnlySampleList<T> samples, int start, int end) where T : struct, System.Numerics.INumber<T>
    {
        double total = 0;
        for (int i = start; i < end; i++) total += double.CreateChecked(samples[i]);
        return total;
    }
}
