using Watermelon.CoreClient;
using Watermelon.Desktop.Models;
using Watermelon.Desktop.Services;
using Watermelon.Ipc.V1;
using Xunit;

namespace Watermelon.Desktop.Tests;

public sealed class FormattersTests
{
    [Fact]
    public void BytesUsesTheLargestUnit()
    {
        // The decimal separator belongs to the current culture, so the test
        // checks the unit and the scaled value instead of a literal string.
        Assert.Equal("0 B", Formatters.Bytes(0));
        Assert.EndsWith(" KB", Formatters.Bytes(1024));
        Assert.EndsWith(" MB", Formatters.Bytes(1024 * 1024 + 512 * 1024));
    }

    [Fact]
    public void PercentClampsOutOfRangeValues()
    {
        Assert.Equal(0, Formatters.Percent(0, 0));
        Assert.Equal(50, Formatters.Percent(50, 100));
        Assert.Equal(100, Formatters.Percent(200, 100));
    }

    [Fact]
    public void DurationFormatsHoursAndMinutes()
    {
        Assert.Equal("-", Formatters.Duration(0));
        Assert.Equal("1:05", Formatters.Duration(65));
        Assert.Equal("1:00:05", Formatters.Duration(3605));
    }
}

public sealed class PipeNamesTests
{
    [Fact]
    public void ThePipeNameIsStableAndNormalized()
    {
        var first = PipeNames.ForDataDirectory(@"C:\Data\Watermelon");
        var second = PipeNames.ForDataDirectory(@"c:/data/watermelon");
        Assert.Equal(first, second);
        Assert.StartsWith("watermelon-", first);
        Assert.Equal("watermelon-".Length + 16, first.Length);
    }

    [Fact]
    public void DifferentDirectoriesGetDifferentNames()
    {
        Assert.NotEqual(
            PipeNames.ForDataDirectory(@"C:\One"),
            PipeNames.ForDataDirectory(@"C:\Two"));
    }
}

public sealed class TaskRowTests
{
    private static TaskDto Dto(string state) => new()
    {
        Id = "task-1",
        JobId = "job-1",
        Title = "Example",
        Url = "https://example.com/v",
        State = state,
    };

    [Fact]
    public void ACompletedRowWithAFileCanBeOpened()
    {
        var row = new TaskRow(Dto("completed"));
        Assert.False(row.CanOpen);

        row.SetLibrary("entry-1", @"C:\out\video.mp4");
        Assert.True(row.CanOpen);
        Assert.True(row.CanReveal);
        Assert.True(row.CanDrag);
    }

    [Fact]
    public void AMissingPathDisablesTheFileActions()
    {
        var row = new TaskRow(Dto("completed"));
        row.SetLibrary("entry-1", @"C:\out\video.mp4");
        row.SetLibrary("entry-1", string.Empty);
        Assert.False(row.CanOpen);
    }

    [Fact]
    public void OnlyActiveStatesOfferPause()
    {
        Assert.True(new TaskRow(Dto("pending")).CanPause);
        Assert.True(new TaskRow(Dto("running")).CanPause);
        Assert.False(new TaskRow(Dto("completed")).CanPause);
        Assert.True(new TaskRow(Dto("failed")).CanResume);
    }

    [Fact]
    public void AFailedRowReportsTheTranslatedError()
    {
        var dto = Dto("failed");
        dto.Error = new ErrorDto { Code = "engine.disk_full", Message = "no space" };
        var row = new TaskRow(dto);
        Assert.False(string.IsNullOrEmpty(row.ErrorMessage));
        Assert.NotEqual("engine.disk_full", row.ErrorMessage);
    }
}

public sealed class ErrorMessageTests
{
    [Fact]
    public void AMissingFileHasItsOwnSentence()
    {
        var text = ErrorMessage.ForCode("library.file_missing");
        Assert.False(string.IsNullOrEmpty(text));
        Assert.NotEqual("library.file_missing", text);
    }

    [Fact]
    public void AMissingToolchainIsNotReportedAsABrokenDownload()
    {
        var text = ErrorMessage.ForCode("engine.not_available");
        Assert.NotEqual("engine.not_available", text);
        Assert.NotEqual("error.request.failed", text);
    }

    [Fact]
    public void ARequestExceptionKeepsItsCode()
    {
        var text = ErrorMessage.Describe(new CoreRequestException("library.file_missing", "gone"));
        Assert.Equal(ErrorMessage.ForCode("library.file_missing"), text);
    }
}
