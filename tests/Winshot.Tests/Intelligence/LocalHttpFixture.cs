using System.Net;
using System.Net.Http;

namespace Winshot.Tests.Intelligence;

internal sealed class LocalHttpFixture(Func<HttpRequestMessage, byte[], CancellationToken, Task<HttpResponseMessage>> reply)
    : HttpMessageHandler
{
    protected override async Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
    {
        using var body = new MemoryStream();
        if (request.Content != null) await request.Content.CopyToAsync(body, cancellationToken);
        return await reply(request, body.ToArray(), cancellationToken);
    }

    public static HttpResponseMessage Reply(HttpStatusCode status, string body = "") =>
        new(status) { Content = new StringContent(body) };
}
