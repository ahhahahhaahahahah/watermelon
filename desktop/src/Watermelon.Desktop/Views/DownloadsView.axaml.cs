using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Platform.Storage;
using Watermelon.Desktop.Models;
using Watermelon.Desktop.ViewModels;

namespace Watermelon.Desktop.Views;

/// <summary>
/// Downloads view.
///
/// A card is a drag source for its finished file: dragging the preview or the
/// title hands the file to Explorer or another application, while a click
/// without movement opens the video. The pressed event is kept because the drag
/// operation needs the original press that started it.
/// </summary>
public partial class DownloadsView : UserControl
{
    private const double DragThreshold = 6;

    private TaskRow? _pressedRow;
    private PointerPressedEventArgs? _pressEvent;
    private Point _pressPoint;
    private bool _dragging;

    public DownloadsView()
    {
        InitializeComponent();
    }

    private void OnPreviewPressed(object? sender, PointerPressedEventArgs e)
    {
        if (sender is not Control control || control.DataContext is not TaskRow row)
        {
            return;
        }
        if (!e.GetCurrentPoint(control).Properties.IsLeftButtonPressed)
        {
            return;
        }
        _pressedRow = row;
        _pressEvent = e;
        _pressPoint = e.GetPosition(this);
        _dragging = false;
        e.Pointer.Capture(control);
        e.Handled = true;
    }

    private async void OnPreviewMoved(object? sender, PointerEventArgs e)
    {
        if (_pressedRow is null || _pressEvent is null || _dragging)
        {
            return;
        }
        if (!e.GetCurrentPoint(this).Properties.IsLeftButtonPressed)
        {
            ResetPress();
            return;
        }
        var point = e.GetPosition(this);
        if (Math.Abs(point.X - _pressPoint.X) < DragThreshold
            && Math.Abs(point.Y - _pressPoint.Y) < DragThreshold)
        {
            return;
        }
        if (!_pressedRow.CanDrag)
        {
            return;
        }
        var row = _pressedRow;
        var pressed = _pressEvent;
        _dragging = true;
        var top = TopLevel.GetTopLevel(this);
        if (top is null)
        {
            ResetPress();
            return;
        }
        try
        {
            var file = await top.StorageProvider.TryGetFileFromPathAsync(row.PrimaryPath);
            if (file is null)
            {
                return;
            }
            var transfer = new DataTransfer();
            transfer.Add(DataTransferItem.CreateFile(file));
            await DragDrop.DoDragDropAsync(pressed, transfer, DragDropEffects.Copy);
        }
        catch (Exception)
        {
            // The drop target can disappear or refuse the data; the file stays
            // where it is and the card remains usable.
        }
        finally
        {
            ResetPress();
        }
    }

    private void OnPreviewReleased(object? sender, PointerReleasedEventArgs e)
    {
        var row = _pressedRow;
        var open = !_dragging;
        ResetPress();
        if (!open || row is null || !row.CanOpen)
        {
            return;
        }
        if (DataContext is DownloadsViewModel viewModel
            && viewModel.OpenCommand.CanExecute(row))
        {
            viewModel.OpenCommand.Execute(row);
        }
    }

    private void ResetPress()
    {
        _pressEvent?.Pointer.Capture(null);
        _pressedRow = null;
        _pressEvent = null;
        _dragging = false;
    }
}
