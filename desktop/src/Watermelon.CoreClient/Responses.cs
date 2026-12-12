using Watermelon.Ipc.V1;

namespace Watermelon.CoreClient;

/// <summary>
/// Convenience helpers for reading responses without repeating null checks.
/// </summary>
public static class Responses
{
    public static bool TryGetError(Response response, out string code, out string message)
    {
        if (response.KindCase == Response.KindOneofCase.Error)
        {
            code = response.Error.Code;
            message = response.Error.Message;
            return true;
        }
        code = string.Empty;
        message = string.Empty;
        return false;
    }

    public static Response EnsureSuccess(Response response)
    {
        if (TryGetError(response, out var code, out var message))
        {
            throw new CoreRequestException(code, message);
        }
        return response;
    }
}

/// <summary>Raised when the core rejects a request with a stable error code.</summary>
public sealed class CoreRequestException : Exception
{
    public CoreRequestException(string code, string message)
        : base(message)
    {
        Code = code;
    }

    public string Code { get; }
}
