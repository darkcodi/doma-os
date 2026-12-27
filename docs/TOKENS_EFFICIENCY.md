# Token efficiency

How coding agents get a lot done here without using up the owner's limit. The rules come from the night of December 24, 2026, when dozens of agents built most of Doma and their token use was measured.

Saving tokens never means testing less. It means not paying twice for the same thing.

## Where the tokens go

**Each step sends the whole conversation again.** A step is one round of tool calls and their answers. What it costs depends mostly on how long the conversation already is, and hardly on what the step does.

| Tokens | Weight | Share that night |
| --- | --- | --- |
| Written by the agent | 5 | 15% |
| New in the conversation, or no longer in the cache | 1.25 | 45% |
| Read again from the cache | 0.1 | 41% |

The weights are rough and relative to one token of plain input. Two things follow from them:

- **A long conversation makes everything expensive.** The same step costs four times as much at 600,000 tokens as at 150,000.
- **Waiting is expensive.** The cache of those agents expired after five minutes. The next step then paid for the whole conversation at 1.25 instead of 0.1, about 12 times as much. Some sessions keep their cache for an hour.

## Rules for every agent

1. **Do more in each step.** Put several edits and the test run into one command. Send calls that don't depend on each other together.
2. **Never poll.** Use one command that ends when the thing itself has happened. If your harness wakes you when a background command ends, use that: waiting then costs nothing.
3. **Print little.** Use `| tail -20`, `--message-format short`, or a search for the errors. Whatever you print is sent again with every later step.
4. **Read once, and only the part you need.** Search first, then read those lines. Scale pictures down, and look at them once.
5. **Stop when it works and is tested.** No second look, no polish, no extra measurements. One review round is enough, and very rare cases can wait.
6. **Hand over before you get slow.** At about 300,000 tokens, commit, write down what is left, and end. A fresh agent goes on for less.
7. **Commit each piece as soon as it works.** The next agent then reads a commit and not your conversation.

## Rules for whoever starts other agents

1. **One job, one fresh agent.** Give it the goal, the files to read, what is already ruled out and when it is done.
2. **Put shared knowledge into a file.** One short page of rules and decisions is cheaper than every agent finding out the same things again.
3. **Split by files, so that nobody waits for anybody.** Start a step as soon as what it really needs is there.
4. **Everybody tests their own part, and one tests the whole.** On 27 December, ten agents built at once, and several ran tests of whole systems. Each of those compiles all of Doma and kept one of six places for 10 to 15 minutes, while eleven commands waited. Say in each task that the agent leaves them to you, and run them once, when the parts are together.
5. **Put finished parts together at once,** in a worktree of its own, while the version before is still being packed or uploaded. Take the parts that others build on first, and let the rest rebase onto it.
6. **Check what is already running before you start something.** That night, some steps ran twice, and others waited for work they didn't need.
7. **Ask for short reports:** what is done, how it was tested and what is still open.
8. **Let scripts watch.** Finished jobs, the limit, the disk and the load of the computer don't need an agent that looks at them. Neither do the agents themselves: a script that ends when the record of one hasn't grown for 12 minutes wakes you in time. Two that had hung for hours were noticed only by chance.
9. **Limit the computer, too.** Dozens of builds at once slow each other down while the agents wait. [Builds stand in line](../AGENTS.md#builds-stand-in-line) here, so that the owner can still use it.
10. **Measure early.** Most harnesses record the tokens of each step. Add them up for each agent with the weights above after the first hour, not at the end of the night.

## What it brought

The share of the weekly limit used per hour that night:

| Time | Per hour |
| --- | --- |
| Around midnight, before most of these rules | about 9% |
| 1 to 2 AM | 4% |
| 2 to 3 AM | 2% |
| From 4 AM | less than 1% |

Not all of that comes from the rules. Fewer agents were running later on, and more of the time went into compiling and virtual machines. How much each rule saved wasn't measured.
