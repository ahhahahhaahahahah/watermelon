using System.Text;

namespace Watermelon.CoreClient;

/// <summary>
/// Named pipe naming shared with the Rust core.
///
/// The name is derived from the normalized data directory with FNV-1a, so two
/// installations with different profiles never share a channel.
/// </summary>
public static class PipeNames
{
    public static string ForDataDirectory(string dataDirectory)
    {
        var normalized = Path.GetFullPath(dataDirectory)
            .Replace('/', '\\')
            .ToLowerInvariant();
        var hash = Fnv1a(Encoding.UTF8.GetBytes(normalized));
        return $"watermelon-{hash:x16}";
    }

    private static ulong Fnv1a(byte[] bytes)
    {
        var hash = 0xcbf29ce484222325UL;
        foreach (var value in bytes)
        {
            hash ^= value;
            hash *= 0x100000001b3UL;
        }
        return hash;
    }
}
