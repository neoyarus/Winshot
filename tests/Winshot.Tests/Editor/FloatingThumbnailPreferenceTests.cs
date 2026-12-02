using Xunit;

namespace Winshot.Tests;

public class FloatingThumbnailPreferenceTests
{
    [Theory]
    [InlineData("dismiss", ThumbnailClickAction.Dismiss)]
    [InlineData("openEditor", ThumbnailClickAction.OpenEditor)]
    [InlineData("copy", ThumbnailClickAction.Copy)]
    [InlineData("nothing", ThumbnailClickAction.Nothing)]
    [InlineData("openInBrowser", ThumbnailClickAction.Dismiss)]
    [InlineData(null, ThumbnailClickAction.Dismiss)]
    public void ClickActionReadsPersistedValues(string? value, ThumbnailClickAction expected) =>
        Assert.Equal(expected, ThumbnailClickActionExtensions.Parse(value));

    [Theory]
    [InlineData("dismiss", ThumbnailEditBehavior.Dismiss)]
    [InlineData("keep", ThumbnailEditBehavior.Keep)]
    [InlineData("returnAfterClose", ThumbnailEditBehavior.ReturnAfterClose)]
    [InlineData("returnLater", ThumbnailEditBehavior.Dismiss)]
    [InlineData(null, ThumbnailEditBehavior.Dismiss)]
    public void EditBehaviorReadsPersistedValues(string? value, ThumbnailEditBehavior expected) =>
        Assert.Equal(expected, ThumbnailEditBehaviorExtensions.Parse(value));

    [Fact]
    public void DismissBehaviorLeavesNoEditingState()
    {
        var state = new ThumbnailEditingState();
        Assert.Equal(ThumbnailEditingState.OpenResult.DismissPreview, state.EditorWillOpen(ThumbnailEditBehavior.Dismiss));
        Assert.False(state.IsEditing);
        Assert.False(state.IsSuspended);
        Assert.Equal(ThumbnailEditingState.CloseResult.Ignored, state.EditorDidClose());
    }

    [Fact]
    public void KeptPreviewStaysEditingUntilEveryEditorCloses()
    {
        var state = new ThumbnailEditingState();
        Assert.Equal(ThumbnailEditingState.OpenResult.KeepPreview, state.EditorWillOpen(ThumbnailEditBehavior.Keep));
        Assert.Equal(ThumbnailEditingState.OpenResult.KeepPreview, state.EditorWillOpen(ThumbnailEditBehavior.Keep));
        Assert.Equal(2, state.OpenEditorCount);
        Assert.Equal(ThumbnailEditingState.CloseResult.StillEditing, state.EditorDidClose());
        Assert.Equal(ThumbnailEditingState.CloseResult.FinishedEditing, state.EditorDidClose());
        Assert.Equal(new ThumbnailEditingState(), state);
    }

    [Fact]
    public void SuspendedPreviewReturnsOnlyAfterEveryEditorCloses()
    {
        var state = new ThumbnailEditingState();
        Assert.Equal(ThumbnailEditingState.OpenResult.SuspendPreview, state.EditorWillOpen(ThumbnailEditBehavior.ReturnAfterClose));
        Assert.True(state.ReturnsOnNextEditorClose);
        Assert.Equal(ThumbnailEditingState.OpenResult.KeepPreview, state.EditorWillOpen(ThumbnailEditBehavior.ReturnAfterClose));
        Assert.False(state.ReturnsOnNextEditorClose);
        Assert.Equal(ThumbnailEditingState.CloseResult.StillEditing, state.EditorDidClose());
        Assert.True(state.ReturnsOnNextEditorClose);
        Assert.Equal(ThumbnailEditingState.CloseResult.ReturnToStack, state.EditorDidClose());
        Assert.Equal(new ThumbnailEditingState(), state);
    }

    [Fact]
    public void StackingUpdatesFirstMatchingEntryOnly()
    {
        var plan = new FloatingThumbnailStackPlan(["a", "b", "b"], "b", stacking: true);
        Assert.Equal(1, plan.UpdateIndex);
        Assert.Empty(plan.DismissIndices);
    }

    [Fact]
    public void UntaggedPreviewsNeverMatch()
    {
        var plan = new FloatingThumbnailStackPlan([null, null], null, stacking: true);
        Assert.Null(plan.UpdateIndex);
        Assert.Empty(plan.DismissIndices);
    }

    [Fact]
    public void ReplaceDismissesEveryPreviewExceptTheOneBeingUpdated()
    {
        var plan = new FloatingThumbnailStackPlan(["a", "b", null, "c"], "b", stacking: false);
        Assert.Equal(1, plan.UpdateIndex);
        Assert.Equal(new[] { 0, 2, 3 }, plan.DismissIndices);
        var fresh = new FloatingThumbnailStackPlan(["a", null], "new", stacking: false);
        Assert.Null(fresh.UpdateIndex);
        Assert.Equal(new[] { 0, 1 }, fresh.DismissIndices);
    }
}
