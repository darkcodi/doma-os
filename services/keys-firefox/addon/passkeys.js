// Answers a page that asks for a passkey. The page's own functions are changed from here, so nothing of this add-on is in the page:
// no script that it could change, and no message that it could read.
"use strict";

if (isSecureContext && window.PublicKeyCredential) {
  const page = window.wrappedJSObject;
  const own = navigator.credentials;
  const proto = page.CredentialsContainer.prototype;
  const real = { get: CredentialsContainer.prototype.get, create: CredentialsContainer.prototype.create };

  const text = (bytes) => new Uint8Array(bytes.buffer ?? bytes, bytes.byteOffset ?? 0, bytes.byteLength).toBase64({ alphabet: "base64url", omitPadding: true });
  const bytes = (text) => Uint8Array.fromBase64(text, { alphabet: "base64url" }).buffer;
  // Everything of a question, with the bytes as text, as `parseCreationOptionsFromJSON` reads it.
  const plain = (value) => {
    if (value === null || typeof value !== "object") return value;
    if (ArrayBuffer.isView(value) || Object.prototype.toString.call(value) === "[object ArrayBuffer]") return text(value);
    if (Array.isArray(value)) return value.map(plain);
    return Object.fromEntries(Object.entries(value).filter(([key]) => key !== "signal").map(([key, one]) => [key, plain(one)]));
  };

  const credential = (answer) => {
    const { response } = answer;
    const made = { id: answer.id, type: "public-key", rawId: bytes(answer.id), authenticatorAttachment: "platform" };
    const inside = {};
    for (const [key, value] of Object.entries(response)) if (value !== null && key !== "transports" && key !== "publicKeyAlgorithm") inside[key] = bytes(value);
    if (response.attestationObject) {
      const { transports, publicKeyAlgorithm } = response;
      const { publicKey, authenticatorData } = inside;
      delete inside.publicKey;
      delete inside.authenticatorData;
      Object.assign(inside, {
        getTransports: () => cloneInto(transports, page),
        getPublicKeyAlgorithm: () => publicKeyAlgorithm,
        getPublicKey: () => cloneInto(publicKey, page),
        getAuthenticatorData: () => cloneInto(authenticatorData, page),
      });
    }
    made.response = inside;
    made.getClientExtensionResults = () => cloneInto(answer.clientExtensionResults, page);
    made.toJSON = () => cloneInto(answer, page);
    const there = cloneInto(made, page, { cloneFunctions: true });
    const kind = response.attestationObject ? page.AuthenticatorAttestationResponse : page.AuthenticatorAssertionResponse;
    page.Object.setPrototypeOf(there.wrappedJSObject.response, kind.prototype);
    page.Object.setPrototypeOf(there.wrappedJSObject, page.PublicKeyCredential.prototype);
    return there;
  };

  const over = (name) => function (options) {
    // A copy of our own. What the page has could change while somebody thinks.
    const asked = options?.publicKey ? plain(cloneInto(options.publicKey, globalThis)) : null;
    const signal = options?.signal;
    return new page.Promise(exportFunction(async (done, failed) => {
      try {
        if (asked) {
          const number = crypto.randomUUID();
          signal?.addEventListener("abort", () => {
            browser.runtime.sendMessage({ ask: "enough", passkey: number });
            failed(signal.wrappedJSObject.reason);
          });
          const ask = { ask: `${name}-passkey`, passkey: number, answer: true, mediation: options.mediation, options: asked };
          const answer = await browser.runtime.sendMessage(ask);
          if (answer.credential) return done(credential(answer.credential));
          if (answer.refused) return failed(new page.DOMException("The operation was not allowed.", "NotAllowedError"));
        }
        // Not ours: a security key, or something else than a passkey.
        real[name].call(own, options).then(done, failed);
      } catch (problem) {
        failed(new page.DOMException(String(problem), "UnknownError"));
      }
    }, page));
  };

  exportFunction(over("get"), proto, { defineAs: "get" });
  exportFunction(over("create"), proto, { defineAs: "create" });
  const yes = () => page.Promise.resolve(true);
  exportFunction(yes, page.PublicKeyCredential, { defineAs: "isUserVerifyingPlatformAuthenticatorAvailable" });
}
