# Contributing

**The owner has approved [the design](../design/README.md), and Doma is being built.** [Status](STATUS.md) says what works and what is missing. Doma is released under the [MIT License](../LICENSE), and contributions come under the same license.

## What helps now

- **Question a decision.** [Decisions](DECISIONS.md) gives the reasons. Yours count most if you have run into the problem yourself.
- **Check what these docs filled in.** Nobody has reviewed [these details](DECISIONS.md#filled-in-by-these-docs) yet.
- **Break the plan.** Find a way to lose a file, leak a secret or run code just by reading a repository. [Security](SECURITY.md) and [Architecture](ARCHITECTURE.md#when-something-fails) say what should stop you.

## What doesn't fit

Support for other desktops, for apps that need one of them, or for other distributions. The same goes for a dark mode and for custom themes, docks and panels. Doma OS is [one system](VISION.md#what-doma-leaves-out), and its parts are free to rely on each other.

## Settling a decision

1. Write down what you tried and what happened. A small working trial beats an argument.
2. Once the owner has agreed, move the question from **Open** to **Settled** in [Decisions](DECISIONS.md), with the reason if it isn't obvious.
3. Update the pages that call it proposed.

## Changing these docs

- Every fact has one home. Link to it from elsewhere.
- Use the words in the [glossary](GLOSSARY.md). If you need a new one, add it there.
- Say what Doma does, in short sentences. Mark anything not agreed yet as proposed, and list it in [Decisions](DECISIONS.md).
- Keep to libraries whose licenses fit the MIT License. [HEIC](DECISIONS.md#pictures) is the one format with patents, and a build can be without it.
- If you change what the README promises, check that the [roadmap](ROADMAP.md#where-each-promise-is-kept) still has a milestone and a test for it.

## Changing the code

[Development](DEVELOPMENT.md) describes the way from a failing case to a commit, and [Testing](TESTING.md) which test to write. Four rules apply to every change:

- It comes with the cheapest test that would have caught the problem.
- It stays within the [performance budgets](PERFORMANCE.md#budgets).
- A setting declares its [scope, storage and activation](PROFILES.md#three-questions-about-every-setting).
- A person approves every changed reference picture.
