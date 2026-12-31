// Answers a page that asks for a passkey. The page's own functions are changed from here, so nothing of this add-on is in the page:
// no script that it could change, and no message that it could read. Whatever isn't for Doma Keys goes on to Firefox, which then asks
// for a security key, as without this add-on. That counts for every mistake in here, too.
"use strict";

// For the message about a field in page.js: the question of a page that waits until somebody chooses a passkey in the list there.
// It stays in here until then. Such a page can stand in a tab for days, and nothing may run for it.
let passkeyThatWaits = () => ({});

if (isSecureContext && window.PublicKeyCredential) {
  const page = window.wrappedJSObject;
  const own = navigator.credentials;
  const real = { get: CredentialsContainer.prototype.get, create: CredentialsContainer.prototype.create };
  const open = new Map(); // What the page waits for, by our own number.
  let waits = null; // The number of the one that waits for the list at a field.
  // How often somebody has used this page, and how often they had when they said no.
  let [used, saidNo] = [0, -1];
  for (const kind of ["mousedown", "touchend", "keydown"]) addEventListener(kind, (event) => (used += event.isTrusted), true);

  const tell = (message) => browser.runtime.sendMessage(message);
  const text = (bytes) => new Uint8Array(bytes.buffer ?? bytes, bytes.byteOffset ?? 0, bytes.byteLength).toBase64({ alphabet: "base64url", omitPadding: true });
  const bytes = (text) => Uint8Array.fromBase64(text, { alphabet: "base64url" }).buffer;
  // Everything of a question, with the bytes as text, as `parseCreationOptionsFromJSON` reads it. Read piece by piece, because a site can have
  // put it into objects of its own that nobody can copy whole. Half a letter at the end of a name is one that no other program could read.
  const plain = (value, deep = 0) => {
    if (typeof value === "string") return value.toWellFormed();
    if (typeof value === "function" || deep > 20) return undefined;
    if (value === null || typeof value !== "object") return value;
    if (ArrayBuffer.isView(value) || Object.prototype.toString.call(value) === "[object ArrayBuffer]") return text(cloneInto(value, globalThis));
    if (Array.isArray(value)) return Array.from(value, (one) => plain(one, deep + 1));
    return Object.fromEntries(Object.entries(value).map(([key, one]) => [key, plain(one, deep + 1)]));
  };

  // Answers with a promise of the page's own kind.
  const later = (work) => new page.Promise(exportFunction((done, failed) => void work(done, failed), page));
  // Read in the page itself: Firefox makes the reason only when somebody looks at it, and whoever looks first has it for itself.
  const reason = (signal) => page.Reflect.get(signal.wrappedJSObject, "reason");
  const problem = (name) => new page.DOMException("The operation was not allowed.", name);

  // Whether Doma Keys is there. Nobody but the messenger can say so, and an old one doesn't answer.
  const isThere = async () => {
    const none = new Promise((done) => setTimeout(done, 2000));
    const answer = await Promise.race([tell({ ask: "ready", answer: true }), none]).catch(() => null);
    return answer?.passkeys === true;
  };

  // Firefox only asks in a window that somebody is in, and that of Doma has just closed.
  const isBack = async () => {
    if (!document.hasFocus()) await new Promise((done) => {
      addEventListener("focus", done, { once: true });
      setTimeout(done, 1000);
    });
  };

  // A frame of another site gets nothing. Only Firefox can ask for a security key there and say in the answer where it was.
  const isAlone = () => {
    try {
      for (let one = window; one !== one.parent; one = one.parent) if (one.parent.origin !== origin) return false;
      return true;
    } catch {
      return false;
    }
  };

  const credential = (answer) => {
    const { response, clientExtensionResults: says } = answer;
    const { transports, publicKeyAlgorithm, publicKey, authenticatorData, ...rest } = response;
    const isNew = Boolean(rest.attestationObject);
    const inside = Object.fromEntries(Object.entries(rest).map(([key, value]) => [key, bytes(value)]));
    const give = (value) => () => cloneInto(value, page);
    if (isNew) {
      Object.assign(inside, {
        getTransports: give(transports),
        getPublicKeyAlgorithm: give(publicKeyAlgorithm),
        getPublicKey: give(bytes(publicKey)),
        getAuthenticatorData: give(bytes(authenticatorData)),
      });
    } else inside.authenticatorData = bytes(authenticatorData);
    const secrets = says.prf?.results;
    const results = secrets && Object.fromEntries(Object.entries(secrets).map(([key, value]) => [key, bytes(value)]));
    const made = {
      id: answer.id,
      type: answer.type,
      rawId: bytes(answer.id),
      authenticatorAttachment: answer.authenticatorAttachment,
      response: inside,
      getClientExtensionResults: give(results ? { ...says, prf: { ...says.prf, results } } : says),
      toJSON: give(answer),
    };
    const there = cloneInto(made, page, { cloneFunctions: true });
    const kind = isNew ? page.AuthenticatorAttestationResponse : page.AuthenticatorAssertionResponse;
    page.Object.setPrototypeOf(there.wrappedJSObject.response, kind.prototype);
    page.Object.setPrototypeOf(there.wrappedJSObject, page.PublicKeyCredential.prototype);
    return there;
  };

  const over = (name) => function (options) {
    // A copy of our own. What the page has could change while somebody thinks.
    let asked = null;
    try {
      const all = JSON.stringify(plain(XPCNativeWrapper.unwrap(options).publicKey));
      // One that is too long would end the messenger, and with it the questions of all other pages.
      if (all.length < 300_000) asked = JSON.parse(all);
    } catch {}
    const signal = options?.signal;
    const mediation = String(options?.mediation ?? "");
    const isForList = name === "get" && mediation === "conditional";
    return later(async (done, failed) => {
      if (signal?.aborted) return failed(reason(signal));
      // Looked at in here, because a page can have a `Promise` of its own that begins later and more than once. A click from before is over then.
      const clicked = navigator.userActivation.isActive;
      // `silent` is a page that wants an answer without a window.
      // Somebody can have opened a page behind this one, and come to it later.
      const isOurs = asked && mediation !== "silent" && isAlone() && (isForList || document.visibilityState === "visible");
      const passkey = crypto.randomUUID();
      const ends = () => {
        open.delete(passkey);
        if (waits === passkey) waits = null;
      };
      const asBefore = () => {
        ends();
        real[name].call(own, options).then(done, (why) => failed(signal?.aborted ? reason(signal) : why));
      };
      if (!isOurs) return asBefore();
      // After a no, a page asks again only after the next click in it. Otherwise it could go on until they give in.
      if (saidNo >= 0 && !isForList && !(clicked && used > saidNo)) return failed(problem("NotAllowedError"));
      const finish = (answer) => {
        ends();
        done(credential(answer));
      };
      open.set(passkey, { asked, finish });
      signal?.addEventListener("abort", () => {
        if (!open.has(passkey)) return;
        if (waits !== passkey) tell({ ask: "enough", passkey });
        ends();
        failed(reason(signal));
      });
      let answer;
      try {
        if (isForList) {
          waits = passkey;
          if (await isThere()) return;
        } else answer = await tell({ ask: `${name}-passkey`, answer: true, passkey, mediation, clicked, options: asked });
        if (!open.has(passkey)) return;
        if (answer?.credential) return finish(answer.credential);
      } catch {}
      if (!open.has(passkey)) return;
      if (!answer?.refused) {
        await isBack();
        return asBefore();
      }
      // A page that wanted one without a word has asked nobody.
      if (mediation !== "conditional") saidNo = answer.refused === "NotAllowedError" ? used : -1;
      ends();
      failed(problem(answer.refused));
    });
  };

  passkeyThatWaits = () => (waits ? { passkey: waits, options: open.get(waits).asked } : {});
  browser.runtime.onMessage.addListener((message) => {
    // Without a credential, the click came to nothing, and the page waits for the next one.
    if (message.do === "passkey" && message.credential) open.get(message.passkey)?.finish(message.credential);
  });
  // A page that is gone doesn't say so itself.
  addEventListener("pagehide", () => {
    for (const passkey of open.keys()) if (waits !== passkey) tell({ ask: "enough", passkey });
  });

  const { prototype } = page.CredentialsContainer;
  exportFunction(over("get"), prototype, { defineAs: "get" });
  exportFunction(over("create"), prototype, { defineAs: "create" });

  // What a page can ask before it offers passkeys. Yes only while Doma Keys answers, or sites would offer them where nobody has any.
  const kind = PublicKeyCredential;
  const says = (name, yes) => {
    if (!kind[name]) return;
    const answer = () => later(async (done) => {
      const [there, firefox] = await Promise.all([isAlone() && isThere(), kind[name]()]);
      done(cloneInto(there ? yes(firefox) : firefox, page));
    });
    exportFunction(answer, page.PublicKeyCredential, { defineAs: name });
  };
  says("isUserVerifyingPlatformAuthenticatorAvailable", () => true);
  says("isConditionalMediationAvailable", () => true);
  const has = { conditionalGet: true, passkeyPlatformAuthenticator: true, userVerifyingPlatformAuthenticator: true, "extension:prf": true };
  says("getClientCapabilities", (firefox) => ({ ...firefox, ...has }));
}
