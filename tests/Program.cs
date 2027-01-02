using System.Reflection;
using System.Reflection.Emit;
using MelvorDeck;
using System.Text.Json;

void Check(bool ok, string why)
{
    if (!ok) throw new Exception(why);
    Console.WriteLine("OK  " + why);
}

var rates = new Estimate(60);
rates.Spend("Copper", 1200, -30);
rates.Spend("Coal", 422, -20);
rates.Spend("Bars", 10, 10);
rates.Spend("Gold", 30000, -40);
rates.Train("Smithing", 68, false, 3750, 100);
var expected = new Reading("active", "Smithing", "Coal", 1266, "Smithing", 69, 2250);
Check(rates.Result("Smithing") == expected, "limiting input and next level");
var multiDrains = rates.Drains(4)!;
Check(multiDrains.Count == 3 && multiDrains[0].Name == "Coal" && multiDrains[1].Name == "Copper" && multiDrains[2].Name == "Gold", "multiple active drains sorted soonest-first");
rates.Train("Defence", 70, false, 20, 10);
Check(rates.Result("Combat").LevelSeconds == 120 && rates.Result("Combat").Target == 71, "first level among multiple XP gains");
rates.Spend("Arrows", 0, -1);
Check(rates.Result("Combat").Seconds == 0, "depleted");
var none = new Estimate(30);
none.Spend("Unchanged", 1, 0);
none.Train("Fishing", 120, true, 0, 0);
Check(none.Result("Fishing") is { Seconds: null, Target: 0, LevelSeconds: null }, "no loss and level cap");
var missing = new Estimate(0);
missing.Spend("Ore", 20, -1);
missing.Train("Mining", 1, false, 1, 1);
Check(missing.Result("Mining") is { Seconds: null, LevelSeconds: null }, "no sample duration");

// Wine depletion tests
var wine = Calculators.Wine([("Table Wine", 100, 50.0), ("Fine Wine", 10, 20.0)]);
Check(wine is { Item: "Fine Wine", Seconds: 43200, Stock: 10, PerDay: 20.0 }, "soonest wine depletion");
Check(Calculators.Wine([("Unused", 100, 0.0)]) is null, "zero wine usage ignored");

// Ranching food tests
var food = Calculators.RanchingFood([("Wheat", 240, 10.0), ("Hay", 36, 12.0)]);
Check(food is { Item: "Hay", Seconds: 10800, Stock: 36, PerHour: 12.0 }, "soonest ranching food depletion");

// Money net-spend tests
var netDrain = Calculators.Money([("GP", 100000, 5000, 15000, 7200, 25000)]);
Check(netDrain is { Currency: "GP", NetPerHour: -10000, Seconds: 36000 }, "net GP drain with income offset");
var netGain = Calculators.Money([("GP", 100000, 25000, 15000, 7200, 25000)]);
Check(netGain is { Currency: "GP", NetPerHour: 10000, Seconds: null }, "net GP gain when income covers auto-buy");
var immediateShortfall = Calculators.Money([("GP", 5000, 1000, 2000, 1800, 10000)]);
Check(immediateShortfall is { Seconds: 1800 }, "shortfall before next animal rebuy caps ETA");

// Astrology max-points calculation tests
var astro = Calculators.Astrology("Deedree", 1000, [500, 1500, 3000], 10, 2000, 1, 1, 3, 0, 0, 1);
Check(astro is { MaxKnowledge: 3000, MaxSeconds: 400, NextNodeSeconds: 100, IsMaxed: false, TotalNodes: 4 }, "astrology time to max and next node");
var astroMax = Calculators.Astrology("Deedree", 3200, [500, 1500, 3000], 10, 2000, 2, 3, 3, 0, 1, 1);
Check(astroMax is { IsMaxed: true, MaxSeconds: 0, NextNodeSeconds: null, UnlockableNodes: 2 }, "astrology maxed constellation");

// Notice queue dedupe & cooldown tests
var q = new NoticeQueue();
q.Push("new_item", "NEW ITEM!", "Bandit's Axe", "Thieving", 10_000);
q.Push("rare_drop", "RARE DROP!", "Bandit's Axe", "Thieving", 10_100); // deduped with new_item
q.Push("rare_drop", "RARE DROP!", "Ancient Ring", "Fishing", 10_200);
q.Push("bank_full", "BANK FULL!", "Bank is full", "Bank", 10_300, cooldownMs: 30_000);
q.Push("bank_full", "BANK FULL!", "Bank is full", "Bank", 15_000, cooldownMs: 30_000); // cooled down
var snap = q.Snapshot(20_000)!;
Check(snap.Count == 3 && snap[0].Kind == "new_item" && snap[1].Detail == "Ancient Ring" && snap[2].Kind == "bank_full", "notice dedupe and cooldown");

// A lasting problem that repeats keeps one place in the list and gets a new number, so it shows again.
var full = new NoticeQueue();
full.Push("pet", "PET FOUND!", "Finn", "", 1_000);
for (int i = 0; i < 20; i++) full.Push("bank_full", "BANK FULL!", "Items lost", "Bank", 2_000 + i * 600_000L, 600_000, replace: true);
var kept = full.Snapshot(2_000)!;
Check(kept.Count == 2 && kept[0].Kind == "pet" && kept[1].Id == 21, "repeated bank full doesn't push out a pet");

// Banners of problems go when the problem does.
var solved = new NoticeQueue();
solved.Push("stopped", "STOPPED!", "No dough", "Cooking", 1_000, replace: true);
solved.Push("pet", "PET FOUND!", "Finn", "", 1_500);
solved.Clear("stopped");
Check(solved.Snapshot(2_000) is [{ Kind: "pet" }], "a new activity takes the stopped banner away and leaves the rest");
solved.Push("stopped", "STOPPED!", "No dough", "Cooking", 3_000, replace: true);
Check(solved.Snapshot(4_000) is [_, { Kind: "stopped", At: 3_000 }], "stopping again right after that is shown");
solved.Push("stopped", "STOPPED!", "No milk", "Cooking", 5_000, replace: true);
Check(solved.Snapshot(9_000_000) is [{ Kind: "stopped", Detail: "No milk" }], "only the last stop, for as long as nothing is done");
for (int i = 0; i < 9; i++) solved.Push("new_item", "NEW ITEM!", $"Item {i}", "", 9_000_000);
Check(solved.Snapshot(9_000_000) is { Count: 6 } news && news[0].Kind == "stopped" && news[5].Detail == "Item 8", "news doesn't push out a problem");
solved.Push("bank_full", "BANK FULL!", "Items lost", "Bank", 9_100_000, 600_000, replace: true);
solved.Clear("bank_full");
solved.Push("bank_full", "BANK FULL!", "Items lost", "Bank", 9_101_000, 600_000, replace: true);
Check(solved.Snapshot(9_101_000)!.Any(n => n.Kind == "bank_full"), "a bank that is full again says so at once");

var limitA = new object();
// 600 things, one each 2 seconds, and a look each second.
(double? Seconds, bool Learning) Follow(Pace pace, object of, long from, int seconds, Func<int, double> done)
{
    (double?, bool) left = (null, false);
    for (int s = 0; s <= seconds; s++) left = pace.Left(of, done(s) / 600, from + s * 1000);
    return left;
}
var pace = new Pace();
Check(Follow(pace, limitA, 0, 5, s => s / 2) is (null, true), "a limit is not timed from the first seconds");
Check(Follow(pace, limitA, 6_000, 294, s => (s + 6) / 2) is ({ } left, false) && Math.Abs(left - 900) < 3, "150 of 600 in 5 minutes leaves 15 minutes");
Check(Follow(pace, limitA, 301_000, 300, s => 150 + s) is ({ } faster, false) && Math.Abs(faster - 150) < 3, "twice as fast is noticed in 5 minutes");
Check(pace.Left(limitA, 1, 602_000) is (0.0, false), "a reached limit");
Check(pace.Left(new object(), 0.5, 603_000) is (null, true), "another limit starts over");
Check(Follow(new Pace(), limitA, 0, 70, _ => 5) is (null, false), "a limit that doesn't come closer is given up after a minute");
Check(new Pace().Left(limitA, double.NaN, 0) is (null, false), "a limit without a size");
var slept = new Pace();
Follow(slept, limitA, 0, 60, s => s / 2);
Check(slept.Left(limitA, 0.9, 3_600_000) is (null, true), "after a sleep it starts over");
var sold = new Pace();
Follow(sold, limitA, 0, 60, s => s / 2);
Check(sold.Left(limitA, 0.01, 61_000).Seconds == null, "selling products starts over");
var halted = new Pace();
var before = Follow(halted, limitA, 0, 60, s => s / 2);
Check(Follow(halted, limitA, 61_000, 40, _ => 30) is ({ } waits, false) && Math.Abs(waits - before.Seconds!.Value) < 4, "without progress the time stands still");
// The same with a time that the game's own numbers tell.
(double? Seconds, bool Learning) Told(int seconds, Func<int, double> done, Func<int, double> ahead)
{
    var told = new Pace();
    (double?, bool) left = (null, false);
    for (int s = 0; s <= seconds; s++) left = told.Left(limitA, done(s) / 600, s * 1000, ahead(s));
    return left;
}
Check(Told(0, _ => 0, _ => 1200) is (1200.0, false), "a calculated time is there at once");
Check(Told(200, s => s / 2, s => 1250 - s) is (1050.0, false), "and stays when the steps nearly agree");
Check(Told(60, s => s, s => 1200 - s) is (1140.0, false), "a minute of other steps is not enough against it");
Check(Told(200, s => s, s => 1200 - s) is ({ } real, false) && Math.Abs(real - 400) < 3, "but steps that clearly differ win");
Check(Told(5, s => s / 2, _ => double.NaN) is (null, true), "without a usable number the steps are measured");

Check(Ahead.Actions(0, 1.0 / 600) == 600 && Ahead.Actions(599.0 / 600, 1.0 / 600) == 1, "actions for a number of things");
Check(Ahead.Actions(0.5, 0.15) == 4, "a started action counts whole");
Check(Ahead.Actions(0, 0) == null && Ahead.Actions(0, null) == null && Ahead.Actions(0, double.PositiveInfinity) == null && Ahead.Actions(0, -1) == null, "actions that bring nothing");
Check(Ahead.Crafting(600, 1, 1, 0, 2, 0.5) == 1199.5, "600 in one step of 2 seconds each");
Check(Ahead.Crafting(10, 2, 5, 0, 2, 1) == 93, "5 steps each, 3 of the first one done");
Check(Ahead.Crafting(1, 3, 3, 1, 2, 0) == 4 && Ahead.Crafting(1, 2, 2, 0.5, 2, 0) == 3, "steps that take the next one with them");
// 10 bottles each brew: 6 s to prepare, 1 s each bottle.
Check(Ahead.Brewing(25, 10, 10, 6, 6, 1, 0) == 43, "three brews for 25 bottles");
Check(Ahead.Brewing(4, 4, 10, 0, 6, 1, 0.5) == 3.5 && Ahead.Brewing(5, 4, 10, 0, 6, 1, 0) == 11, "the brew that is going on, and one more");

// Whether the materials last until the limit. 600 bars of 1 ore and 2 coal each.
string? Lacks(double ore, double coal, double actions = 600, double paid = 1, bool chance = false, bool warned = false) =>
    Ahead.Lacks([new("Iron Ore", ore, 1), new("Coal", coal, 2), new("Free", 0, 0)], actions, paid, chance, warned);
Check(Lacks(600, 1200) == null && Lacks(599, 1200) == "Iron Ore" && Lacks(600, 1199) == "Coal", "exactly enough is enough, one less isn't");
Check(Lacks(300, 400) == "Coal", "the one that runs out first is named");
Check(Lacks(480, 960, paid: 0.8, chance: true) == null && Lacks(470, 960, paid: 0.8, chance: true) == null && Lacks(440, 960, paid: 0.8, chance: true) == "Iron Ore", "with luck in it only a clear lack counts");
Check(Lacks(470, 960, paid: 0.8, chance: true, warned: true) == "Iron Ore" && Lacks(480, 960, paid: 0.8, chance: true, warned: true) == null, "once said, it stays until there is enough");

Check(StopReason.Short("Lack of resources available.", "Iron Ore") == "Out of Iron Ore", "what ran out is named");
Check(StopReason.Short("Lack of resources available.", "") == "No bank space" && StopReason.Short("Lack of resources available.", null) == "Lack of resources", "no room in the bank, and not known");
Check(StopReason.Short("Hunting stopped due to no Snares left in Bank.", null) == "Out of Snares", "a hunting trap is named");
Check(StopReason.Short("Something new.", null) == "Something new." && StopReason.Short("", null) == "", "an unknown reason is shown as it is");

var ended = new NoticeQueue();
ended.Push("done", "DONE!", "Iron Bar", "", 1_000, replace: true);
for (int i = 0; i < 9; i++) ended.Push("new_item", "NEW ITEM!", $"Item {i}", "", 9_000_000);
Check(ended.Snapshot(9_000_000)!.Any(n => n.Kind == "done"), "done stays until it is seen or something is started");

Check(Making.By("Crafting", ["Crafting", "Thieving"]) == "Crafting", "an item made now");
Check(Making.By("Thieving", ["Crafting", "Thieving"]) == "", "the same item, but stolen");
Check(Making.By("Cooking", ["Farming"]) == "", "a harvest while cooking isn't cooked");
Check(Making.By(null, ["Crafting"]) == "" && Making.By("Crafting", []) == "", "not known counts as found");

var finds = new NoticeQueue();
finds.Push("new_item", "NEW ITEM!", "Ring", "", 1_000);
finds.Push("new_item", "NEW ITEM!", "Ring Mould", "", 1_100);
finds.Push("rare_drop", "RARE DROP!", "Ring", "Thieving", 9_000);
finds.Push("pet", "PET FOUND!", "Ring", "", 9_000);
finds.Handled("Ring");
Check(finds.Snapshot(9_500) is [{ Detail: "Ring Mould" }, { Kind: "pet" }], "handling an item takes only its own banners away");
finds.Handled("Bread");
Check(finds.Snapshot(9_500)!.Count == 2, "handling another item changes nothing");

var herd = new Missing<string>();
herd.Add("Cow", 5);
herd.Add("Hen", 2);
Check(!herd.Solved(a => a == "Cow" ? 4 : 3) && !herd.Solved(_ => 4), "one animal bought, the other still missing");
Check(herd.Solved(_ => 5) && !herd.Any, "bought: more than at the lowest");
herd.Add("Cow", 5);
Check(herd.Solved(_ => null), "an animal that isn't bought automatically any more isn't missing");

var twice = new Estimate(60);
twice.Spend("Dough", 100, -10);
twice.Spend("Dough", 50, -10);
Check(twice.Drains(4) is { Count: 1 } one && one[0].Seconds == 300, "same name twice keeps the soonest");

static PlotReading Plot(string? crop, double? sec = null, bool ready = false, bool self = false, bool tree = false, string type = "Allotments") => new(crop, ready, sec, self, tree, type);
var farm = Calculators.Farming([Plot("Oak", 10, tree: true), Plot("Carrot", 20, self: true), Plot("Apple", 90), Plot("Potato", 60), Plot(null)])!;
Check(farm is { ReadyCount: 0, NextSeconds: 60, NextCrop: "Potato", EmptyCount: 1, Attention: false }, "the next crop is one to harvest by hand");
Check(Calculators.Farming([Plot("Carrot", 20, self: true), Plot("Oak", 10, tree: true)]) is { NextSeconds: null, ReadyCount: 0, EmptyCount: 0 }, "nothing to wait for when the game harvests");
Check(Calculators.Farming([Plot("Carrot", ready: true, self: true)]) is { ReadyCount: 1, Attention: true }, "a crop left standing is ready, also with auto-harvest");
Check(Calculators.Farming([]) == null, "no plots, no farming");
var fields = Calculators.Farming([Plot("Wheat", 90, type: "MillFarm"), Plot("Lettuce", ready: true), Plot("Wheat", 60, type: "MillFarm"), Plot(null, type: "Herbs"),
    Plot("Lettuce", 30), Plot("Lettuce", ready: true), Plot("Carrot", 20, self: true), Plot("Sunflower", 10, tree: true, type: "Flowers"), Plot(null, type: "Herbs")])!;
Check(fields.Crops!.SequenceEqual([new("MillFarm", "Wheat", 0, 60), new("Allotments", "Lettuce", 2, 30), new("Herbs", "", 0, null, 2)]), "each crop once, with its type, and the empty plots");

var pay = new IncomeMemory<string>();
Dictionary<string, double> none1 = [], thieving = new() { ["GP"] = 42_000 }, mining = new() { ["GP"] = 5_000 };
Check(pay.Rates(true, 0, none1, 1_000) == null, "income isn't known at the start");
Check(pay.Rates(true, 60, thieving, 60_000) == thieving && pay.Rates(true, 0, none1, 61_000) == thieving, "a new activity keeps the last income at first");
Check(pay.Rates(true, 45, mining, 106_000) == mining, "until its own is known");
Check(pay.Rates(true, 0, none1, 285_999) == mining && pay.Rates(true, 0, none1, 286_000) == none1, "but not for longer than three minutes");
Check(pay.Rates(false, 0, none1, 290_000) == none1 && pay.Rates(true, 0, none1, 291_000) == none1, "no income while idle");

var baited = new Estimate(60);
baited.Spend("Worm", 10, -10, optional: true);
Check(baited.Drains(4) is { Count: 1 } bait && bait[0] is { Optional: true, Potion: null }, "bait is marked as optional");

var potion = new Estimate(60);
potion.Spend("Cooking Potion", 10, -10, potion: true);
Check(potion.Result("Cooking").Seconds == null, "a potion alone doesn't stop the activity");
potion.Spend("Dough", 100, -10);
Check(potion.Result("Cooking") is { Resource: "Dough", Seconds: 600 }, "the activity stops with its material, not its potion");
Check(potion.Drains(1) is { Count: 2 } both && both[0] is { Name: "Cooking Potion", Potion: true } && both[1].Potion == null, "potions are marked and leave room for materials");

// Arguments: a folder for test files, and to check the built mod: the game's data folder, the loader and the mod.
if (args.Length is not (1 or 4) || !OperatingSystem.IsLinux()) throw new Exception("arguments: <test folder> [<game data> <loader> <mod>]");
if (args.Length == 4) GameApi.Check(args[1], args[2], args[3]);
var dir = args[0];
Directory.CreateDirectory(dir);
Snapshot.Publish(dir, new Reading("idle"));
var payload = new Payload(
    expected,
    wine,
    new FarmingReading(true, 2, 900, "Carrot"),
    new RanchingReading(true, 3, 1, 0.72, 0, 0, "Hay", 10800, 36, 12, 4, 15000, 7200, 25000),
    netDrain,
    astro,
    snap,
    multiDrains,
    86400,
    new LimitReading("Iron Bar", 420));
Snapshot.Publish(dir, payload);
var file = Path.Combine(dir, "melvor-deck-v1.json");
Check(File.GetUnixFileMode(file) == (UnixFileMode.UserRead | UnixFileMode.UserWrite), "user-private file");
var bytes = File.ReadAllBytes(file);
Check(bytes.Length < 4096, $"compact payload ({bytes.Length} bytes)");
using var document = JsonDocument.Parse(bytes);
Check(document.RootElement.GetProperty("reading").Deserialize<Reading>() == expected, "backwards-compatible reading block");
Check(document.RootElement.GetProperty("astrology").GetProperty("MaxSeconds").GetDouble() == 400, "astrology block serialized");
Check(document.RootElement.GetProperty("notices").GetArrayLength() == 3, "notices array serialized");
Check(document.RootElement.GetProperty("activeDrains").GetArrayLength() == 3 && document.RootElement.GetProperty("activeDrains")[0].GetProperty("Name").GetString() == "Coal", "activeDrains array serialized");
Check(document.RootElement.GetProperty("offlineMax").GetDouble() == 86400, "offline limit serialized");
Check(document.RootElement.GetProperty("limit").GetRawText() == """{"Name":"Iron Bar","Seconds":420}""", "stop condition serialized, with the names the plugin reads");
var unwritten = typeof(Payload).GetProperties().Select(p => JsonNamingPolicy.CamelCase.ConvertName(p.Name)).Where(n => !document.RootElement.TryGetProperty(n, out _));
Check(!unwritten.Any(), $"everything that is read is written{string.Concat(unwritten.Select(n => ", but not " + n))}");

// ModSettings round-trip & defaults
var settingsFile = Path.Combine(dir, "settings.json");
var logged = new List<string>();
var s1 = ModSettings.Load(settingsFile, logged.Add);
Check(s1.Enabled && s1.UseAutoLongestWindow, "default mod settings");
s1.Enabled = false;
s1.SmoothingMode = "selected";
s1.Save(settingsFile, logged.Add);
var s2 = ModSettings.Load(settingsFile, logged.Add);
Check(!s2.Enabled && !s2.UseAutoLongestWindow, "mod settings save/load round-trip");
Check(logged.Count == 0, "nothing logged when settings work");
File.WriteAllText(settingsFile, """{"Enabled": false, "IntervalMs": 3000, "SmoothingMode": "auto", "ClampedIntervalMs": 3000}""");
Check(ModSettings.Load(settingsFile, logged.Add) is { Enabled: false, UseAutoLongestWindow: true } && logged.Count == 0, "settings from an older version still load");
File.WriteAllText(settingsFile, "{ broken");
Check(ModSettings.Load(settingsFile, logged.Add).Enabled && logged is [var unread] && unread.StartsWith("Can't read the settings"), "broken settings are logged and the usual ones used");
s1.Save(Path.Combine(settingsFile, "in-a-file", "settings.json"), logged.Add);
Check(logged is [_, var unsaved] && unsaved.StartsWith("Can't save the settings") && !unsaved.Contains(dir), "settings that can't be saved are logged, without the path");

// Errors in one part
logged.Clear();
Check(new Faults(logged.Add).Summary() == null, "nothing to say when all works");
var faults = new Faults(logged.Add);
for (int i = 0; i < 3; i++) faults.Event("pets", () => throw new MissingMethodException("Method not found: 'Pet.Name'."));
Check(logged is ["Can't show banners for pets: MissingMethodException: Method not found: 'Pet.Name'."], "a broken event is logged once and says what is missing");
faults.Event("pets", () => { });
Check(faults.Summary() == "Can't read: banners for pets. " + Faults.Advice, "the window says what doesn't work");
Check(logged.Count == 1, "events that work in between don't fill the log");
faults.Part("wine", () => throw new InvalidOperationException("in /some/path"));
Check(faults.Summary() == "Can't read: banners for pets, wine. " + Faults.Advice, "all that doesn't work, without the path");
faults.Part("wine", () => { });
faults.Part("wine", () => { });
Check(logged.Count == 3 && logged[1].StartsWith("Can't read wine: InvalidOperationException") && !logged[1].Contains("/some") && logged[2] == "Reading wine works again.", "a reading logs its failure and recovery");
logged.Clear();
// Like a method that uses something the game no longer has: it fails before its first line.
var type = AssemblyBuilder.DefineDynamicAssembly(new("Broken"), AssemblyBuilderAccess.Run).DefineDynamicModule("Broken").DefineType("Broken", TypeAttributes.Public);
var code = type.DefineMethod("Run", MethodAttributes.Public | MethodAttributes.Static, null, []).GetILGenerator();
code.Emit(OpCodes.Pop);
code.Emit(OpCodes.Ret);
var broken = type.CreateType().GetMethod("Run")!.CreateDelegate<Action>();
faults.Event("fish", () => broken());
Check(logged is [var early] && early.Contains("InvalidProgramException"), "a method that can't even start is caught");
new Faults(_ => throw new IOException()).Event("log", () => throw new Exception());
Check(true, "a log that fails doesn't reach the game either");
Parallel.For(0, 1000, i => faults.Event("many", () => throw new Exception()));
Check(logged.Count == 2, "one line, also from many threads");
