using System.Globalization;

namespace Watermelon.Desktop.Services;

/// <summary>
/// Human readable formatting for sizes, speeds, durations and dates.
/// </summary>
public static class Formatters
{
    private static readonly string[] SizeUnits = { "B", "KB", "MB", "GB", "TB" };

    public static string Bytes(ulong value)
    {
        double size = value;
        var unit = 0;
        while (size >= 1024 && unit < SizeUnits.Length - 1)
        {
            size /= 1024;
            unit++;
        }
        return unit == 0
            ? $"{size:0} {SizeUnits[unit]}"
            : $"{size:0.0} {SizeUnits[unit]}";
    }

    public static string Speed(ulong bytesPerSecond)
    {
        return bytesPerSecond == 0 ? string.Empty : $"{Bytes(bytesPerSecond)}/s";
    }

    public static string Duration(ulong seconds)
    {
        if (seconds == 0)
        {
            return "-";
        }
        var span = TimeSpan.FromSeconds(seconds);
        if (span.TotalHours >= 1)
        {
            return $"{(int)span.TotalHours}:{span.Minutes:00}:{span.Seconds:00}";
        }
        return $"{span.Minutes}:{span.Seconds:00}";
    }

    public static string Length(ulong seconds)
    {
        if (seconds == 0)
        {
            return string.Empty;
        }
        var span = TimeSpan.FromSeconds(seconds);
        return span.TotalHours >= 1
            ? $"{(int)span.TotalHours}:{span.Minutes:00}:{span.Seconds:00}"
            : $"{span.Minutes}:{span.Seconds:00}";
    }

    public static string Date(string rfc3339)
    {
        return DateTimeOffset.TryParse(
            rfc3339,
            CultureInfo.InvariantCulture,
            DateTimeStyles.RoundtripKind,
            out var value)
            ? value.LocalDateTime.ToString("yyyy-MM-dd HH:mm", CultureInfo.CurrentCulture)
            : string.Empty;
    }

    public static double Percent(ulong downloaded, ulong total)
    {
        if (total == 0)
        {
            return 0;
        }
        var value = downloaded * 100.0 / total;
        return Math.Clamp(value, 0, 100);
    }
}
