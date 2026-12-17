# noura – Konto: Passkeys und Magic Links

[← noura](../README.md)

**Dateien**: crates/sync-server/src/accounts/ (mod.rs, mail.rs, pages.rs, signups.rs, config.rs, lang.rs, plan.rs), crates/account-web (WASM für Passkey-Zeremonien), Abhängigkeit webauthn-rs 0.5.

## Ablauf (crates/sync-server/src/accounts/mod.rs, Modulkommentar)

- Seiten als askama-Templates mit normalen Formularen. Magic Links funktionieren ohne JavaScript. Das WASM-Modul führt die Passkey-Zeremonie gegen JSON-Routen unter `/account/passkeys/` aus, geprüft wird mit webauthn-rs.
- Sign-up nur für erlaubte E-Mails (NOURA_ALLOWED_EMAILS). **Erlaubte und abgelehnte Adressen bekommen die gleiche Antwort in gleicher Zeit.** Die Mail wird erst nach der Antwort verschickt, sodass sich Adressen nicht über die Antwortzeit erkennen lassen.
- Ein Konto ist erst nach E-Mail-Bestätigung aktiv. Ein Passkey-Sign-up für eine bereits vorhandene Adresse fügt keinen Passkey hinzu, sondern verschickt einen Sign-in-Link.
- Mailversand über SMTP oder Resend. Tageslimit für Sign-ups (NOURA_SIGN_UPS_PER_DAY).

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Die Antwort-Gleichheit gegen User-Enumeration, "Passkey erst nach bestätigter Mail", "vorhandene Adresse → Sign-in-Link statt neuem Passkey" und ein Sign-up-Tageslimit.
- **Anpassen**: Eine WebAuthn-Bibliothek der Zielplattform verwenden (viele Frameworks bringen Passkey-Support mit). Formulare ohne JS als Fallback sind optional.

  - **Beispiel .NET 10** (Quelle: [Microsoft-Doku zu Passkeys](https://learn.microsoft.com/en-us/aspnet/core/security/authentication/passkeys/?view=aspnetcore-10.0), geprüft vom Research Bot): ASP.NET Core Identity bringt ab .NET 10 WebAuthn-Passkeys mit (`SignInManager.MakePasskeyCreationOptionsAsync`, `MakePasskeyRequestOptionsAsync`, `PasskeySignInAsync`, `UserManager.AddOrUpdatePasskeyAsync`). Nötig ist Identity-Schema-Version 3, also eine EF-Migration. Attestation wird standardmäßig nicht validiert, Passkeys zählen als erster Faktor ohne eigenen 2FA-Modus, und fertige Endpoints gibt es nur im Blazor-Template. Bei einem Next.js-Frontend müssen die beiden Options-Endpoints und `navigator.credentials.create/get` selbst gebaut werden. `ServerDomain` in `IdentityPasskeyOptions` explizit setzen, sonst kommt die Relying Party ID aus dem Host-Header. Hinter einem Reverse Proxy außerdem `AllowedHosts` setzen.
