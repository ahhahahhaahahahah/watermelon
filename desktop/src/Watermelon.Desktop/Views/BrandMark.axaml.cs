using System;
using Avalonia.Controls;
using Avalonia.Platform;

namespace Watermelon.Desktop.Views;

/// <summary>Brand mark and the application icon rendered from the same artwork.</summary>
public partial class BrandMark : UserControl
{
    /// <summary>Window and tray icon, built from the same asset as the mark.</summary>
    public static WindowIcon Icon { get; } =
        new(AssetLoader.Open(new Uri("avares://Watermelon/Assets/watermelon.ico")));

    public BrandMark()
    {
        InitializeComponent();
    }
}
