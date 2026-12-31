using System;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Platform;

namespace Watermelon.Desktop.Views;

/// <summary>Brand mark and the application icon rendered from the same artwork.</summary>
public partial class BrandMark : UserControl
{
    /// <summary>Window and tray icon, built from the same asset as the mark.</summary>
    public static WindowIcon Icon { get; } =
        new(AssetLoader.Open(new Uri("avares://Watermelon/Assets/watermelon.ico")));

    /// <summary>True while the mark rotates.</summary>
    public static readonly StyledProperty<bool> IsSpinningProperty =
        AvaloniaProperty.Register<BrandMark, bool>(nameof(IsSpinning));

    public BrandMark()
    {
        InitializeComponent();
        UpdateSpin(IsSpinning);
    }

    public bool IsSpinning
    {
        get => GetValue(IsSpinningProperty);
        set => SetValue(IsSpinningProperty, value);
    }

    protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
    {
        base.OnPropertyChanged(change);
        if (change.Property == IsSpinningProperty)
        {
            UpdateSpin(change.GetNewValue<bool>());
        }
    }

    private void UpdateSpin(bool spinning)
    {
        if (MarkLayer is null)
        {
            return;
        }
        MarkLayer.Classes.Set("spin", spinning);
    }
}
