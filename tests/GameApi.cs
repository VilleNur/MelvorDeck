using System.Reflection;
using System.Runtime.Loader;

internal static class GameApi
{
    // Exercise the real game sample ring and the production mod without starting Steam or loading any saves.
    public static void Check(string gameData, string loaderDir, string modPath)
    {
        AssemblyLoadContext.Default.Resolving += (ctx, name) =>
        {
            foreach (var dir in new[]{gameData, loaderDir})
            {
                var file = Path.Combine(dir, name.Name + ".dll");
                if (File.Exists(file)) return ctx.LoadFromAssemblyPath(file);
            }
            return null;
        };
        var game = Assembly.LoadFrom(Path.Combine(gameData, "GamesByMalcs.Melvor2.dll"));
        var loader = Assembly.LoadFrom(Path.Combine(loaderDir, "MelvorModLoader.dll"));
        var api = loader.GetType("MelvorModLoader.IMod", true)!;
        var mod = Assembly.LoadFrom(modPath).GetTypes().Single(t => api.IsAssignableFrom(t));
        if (Activator.CreateInstance(mod) == null) throw new Exception("Could not instantiate mod");
        var sampleType = game.GetType("GamesByMalcs.Melvor2.Components.Trackers.SampleList`1", true)!;
        var sum = mod.GetMethod("Sum", BindingFlags.Static | BindingFlags.NonPublic)!;
        foreach (var number in new[] {typeof(int), typeof(long), typeof(double)})
        {
            var ring = sampleType.MakeGenericType(number);
            var samples = Activator.CreateInstance(ring, 5)!;
            foreach (int value in new[]{10,20,30,40,50,-1,-2,-3})
            {
                ring.GetMethod("Add")!.Invoke(samples, new[]{Convert.ChangeType(value, number)});
                ring.GetMethod("NextSample")!.Invoke(samples, null);
            }
            var lastThree = (double)sum.MakeGenericMethod(number).Invoke(null, new object[]{samples, 2, 5})!;
            if (lastThree != -6) throw new Exception("Rate included the previous recipe");
            Console.WriteLine($"OK  {number.Name} sample window across ring wrap and recipe change");
        }
        Console.WriteLine("OK  loader interface and mod instantiation");
    }
}
