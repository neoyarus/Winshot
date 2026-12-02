namespace Winshot;

public sealed class RecordingLifecycle
{
    public enum State { Idle, Preparing, Recording, Paused, Stopping }
    public State CurrentState { get; private set; }
    public Guid? SessionID { get; private set; }

    public Guid? Begin()
    {
        if (CurrentState != State.Idle) return null;
        CurrentState = State.Preparing;
        return SessionID = Guid.NewGuid();
    }

    public bool IsCurrent(Guid id) => SessionID == id;
    public bool IsPreparing(Guid id) => IsCurrent(id) && CurrentState == State.Preparing;
    public bool DidStart(Guid id) => IsCurrent(id) && Transition(State.Preparing, State.Recording);
    public bool Pause() => Transition(State.Recording, State.Paused);
    public bool Resume() => Transition(State.Paused, State.Recording);

    public Guid? RequestStop()
    {
        if (CurrentState is State.Idle or State.Stopping) return null;
        CurrentState = State.Stopping;
        return SessionID;
    }

    public bool Finish(Guid id)
    {
        if (!IsCurrent(id) || !Transition(State.Stopping, State.Idle)) return false;
        SessionID = null;
        return true;
    }

    private bool Transition(State from, State to)
    {
        if (CurrentState != from) return false;
        CurrentState = to;
        return true;
    }
}
