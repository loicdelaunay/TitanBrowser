using Microsoft.AspNetCore.Mvc;

namespace TitanFoxSync;

/// <summary>Points d'entrée de l'API (PROTOCOLE.md).</summary>
public static class Api
{
    public const string AuthLimit = "auth";

    public static void Map(WebApplication app)
    {
        var api = app.MapGroup("/api/v1");

        api.MapGet("/info", (SyncService sync) => sync.Info());

        // Sans connexion, avec une limite de débit par adresse IP.
        api.MapPost("/prelogin", (PreloginRequest request, SyncService sync) => sync.Prelogin(request))
            .RequireRateLimiting(AuthLimit);
        api.MapPost("/accounts", async (RegisterRequest request, SyncService sync) =>
                Results.Json(await sync.Register(request), AppJson.Default.SessionResponse, statusCode: StatusCodes.Status201Created))
            .RequireRateLimiting(AuthLimit);
        api.MapPost("/sessions", (LoginRequest request, SyncService sync) => sync.Login(request))
            .RequireRateLimiting(AuthLimit);
        api.MapPost("/recovery/start", (RecoveryStartRequest request, SyncService sync) => sync.RecoveryStart(request))
            .RequireRateLimiting(AuthLimit);
        api.MapPost("/recovery/finish", (RecoveryFinishRequest request, SyncService sync) => sync.RecoveryFinish(request))
            .RequireRateLimiting(AuthLimit);
        api.MapPost("/reset", (ResetRequest request, SyncService sync) => sync.Reset(request))
            .RequireRateLimiting(AuthLimit);

        // Appareil connecté (jeton « Bearer »).
        var user = api.MapGroup("").AddEndpointFilter(async (context, next) =>
        {
            var http = context.HttpContext;
            var header = http.Request.Headers.Authorization.ToString();
            var token = header.StartsWith("Bearer ", StringComparison.OrdinalIgnoreCase) ? header[7..].Trim() : null;
            var caller = await http.RequestServices.GetRequiredService<SyncService>().Authenticate(token);
            caller.AttachTo(http);
            return await next(context);
        });

        user.MapDelete("/sessions/current", async (HttpContext http, SyncService sync) =>
        {
            await sync.Logout(Caller.Of(http));
            return Results.NoContent();
        });

        user.MapGet("/account", (HttpContext http, SyncService sync) => sync.Account(Caller.Of(http)));
        user.MapPut("/account/password", async (HttpContext http, PasswordChangeRequest request, SyncService sync) =>
        {
            await sync.ChangePassword(Caller.Of(http), request);
            return Results.NoContent();
        });
        user.MapPut("/account/recovery", async (HttpContext http, RecoveryChangeRequest request, SyncService sync) =>
        {
            await sync.ChangeRecovery(Caller.Of(http), request);
            return Results.NoContent();
        });
        user.MapDelete("/account", async (HttpContext http, [FromBody] AccountDeleteRequest request, SyncService sync) =>
        {
            await sync.DeleteAccount(Caller.Of(http), request);
            return Results.NoContent();
        });

        user.MapGet("/devices", (HttpContext http, SyncService sync) => sync.Devices(Caller.Of(http)));
        user.MapPatch("/devices/{id}", async (HttpContext http, string id, DeviceRename request, SyncService sync) =>
        {
            await sync.RenameDevice(Caller.Of(http), id, request);
            return Results.NoContent();
        });
        user.MapDelete("/devices/{id}", async (HttpContext http, string id, SyncService sync) =>
        {
            await sync.DeleteDevice(Caller.Of(http), id);
            return Results.NoContent();
        });

        user.MapGet("/records", (HttpContext http, long? since, int? limit, SyncService sync) =>
            sync.Records(Caller.Of(http), since, limit, [.. http.Request.Query["collection"].OfType<string>()]));
        user.MapGet("/records/{collection}/{id}", (HttpContext http, string collection, string id, SyncService sync) =>
            sync.Record(Caller.Of(http), collection, id));
        user.MapPost("/records", (HttpContext http, WriteRequest request, SyncService sync) => sync.Write(Caller.Of(http), request));
        user.MapDelete("/collections/{collection}", (HttpContext http, string collection, SyncService sync) =>
            sync.DeleteCollection(Caller.Of(http), collection));

        user.MapPost("/optimize", (HttpContext http, OptimizeRequest request, Optimizer optimizer) =>
            optimizer.Serve(http, Caller.Of(http), request));

        user.MapGet("/live", async (HttpContext http, SyncService sync, LiveHub live) =>
        {
            if (!http.WebSockets.IsWebSocketRequest)
            {
                throw ApiError.Invalid("Connexion WebSocket attendue.");
            }
            var caller = Caller.Of(http);
            await live.Serve(http, caller, sync.Records(caller, null, 1, []).Revision);
        });
    }

    /// <summary>Transforme les erreurs en réponses JSON lisibles par le navigateur.</summary>
    public static async Task Errors(HttpContext context, RequestDelegate next)
    {
        try
        {
            await next(context);
        }
        catch (ApiError error) when (!context.Response.HasStarted)
        {
            await Write(context, error.Status, error.Code, error.Message);
        }
        catch (BadHttpRequestException error) when (!context.Response.HasStarted)
        {
            var tooLarge = error.StatusCode == StatusCodes.Status413PayloadTooLarge;
            await Write(
                context,
                error.StatusCode,
                tooLarge ? "too_large" : "invalid_request",
                tooLarge ? "La requête dépasse la taille permise par le serveur." : "Requête invalide : " + error.Message);
        }
    }

    public static Task Write(HttpContext context, int status, string code, string message)
    {
        context.Response.Clear();
        context.Response.StatusCode = status;
        return context.Response.WriteAsJsonAsync(new ErrorResponse(code, message), AppJson.Default.ErrorResponse);
    }
}
