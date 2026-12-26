# How I used NVKV in December 2026

The part I wanted to keep was what happened between speaking a rough idea and deciding the result was good enough to ship. The terminal gave me somewhere to watch that happen. The most useful work happened in the checks.

This is a field note from the local setup. The public source tree is an earlier snapshot. The examples below are invented to explain the decisions.

## A change small enough to picture

Suppose I dictate “Make the recording indicator smaller, keep the level bars, and make sure I can still cancel.” There are three separate promises in that sentence. A screenshot can settle two of them. It cannot tell me whether Escape works.

| Promise | Evidence I would ask for | Easy mistake |
| --- | --- | --- |
| Smaller indicator | Compare the old and new bounds at the same scale | Make the screenshot smaller |
| Keep the bars | Feed quiet and loud samples and compare the bars | Leave a perfectly drawn static waveform |
| Keep cancellation | Cancel midway, then deliver a late recognition result | Hide the overlay and paste the text a moment later |

I could pick a design from two cheap previews before rebuilding the app. A reviewer got the original request and the result first. Giving it the implementer's summary first made it too easy to check the summary instead.

## Two ways of speaking to the computer

**Quick Write.** A tap on right Command meant “keep recording”. A second tap or Escape released it. A deliberate hold still behaved like a hold, and a shortcut had to pass through. The little macOS helper waited 350 ms to tell the gestures apart.

Long dictations exposed the tricky case. The helper split a recording at 110 seconds. Sometimes the host ended it early. The next segment had to wait for the previous paste. A delayed timer could otherwise start a recording after I had already stopped. Two unusually short endings in a row were a reason to give up.

[Run the small state machine](../examples/dictation_latch.py) with `python3 examples/dictation_latch.py`. It models the restart race using ordinary function calls. It never presses a key. The lesson from retiring this helper was simple. A global modifier shortcut can outlive the app that needed it.

**HandyStream.** A separate experiment started recognition while I was still talking. There were two potential writers, the live process and the normal file transcription path. Only one should get to paste. The [companion notes](https://github.com/nivokvo/handy-glass/blob/main/bench/STREAM.md) explain what happens when live recognition is slow or cancelled.

## What ran where

- I kept the main conversation in one place. A small edit stayed there. For independent changes the [orchestrator](../agent-kit/skills/orch/SKILL.md) gave each worker a file boundary and a check. A worker could ask a question without taking over the main conversation.
- I ran some GUI work in a second macOS login. It had its own windows, so a browser test could run without moving my cursor. A locked screen, a permission dialog in another login and shared file ownership were all real constraints.
- I received progress in one place. While I was at the computer the task window was enough. Away from it, a short message could bring back a decision. A reply had to find the original task even after the inbox had been offline.
- When a long run got noisy, [context tools](../agent-kit/bin/ctx) let the worker put detail aside. The request, decisions, open questions and evidence for the next check had to survive.

## The experiments I would repeat

**Replay a success carefully.** For a repeated desktop action I kept a short successful sequence and tried it against the current interface. The final state still needed verification. A button can move, and a successful click can leave the wrong window open.

**Treat a correction as a test case.** [K2](../agent-kit/bin/k2) collected recurring corrections. A useful regression test for the example above is to deliver the late result *after* cancellation. A reminder to be careful would never exercise that order of events.

**Search by the failure.** I tried [Isomorph](https://github.com/nivokvo/isomorph) to look for solutions in other fields. “How do I deliver a message to a busy worker?” was a better starting point than a list of terminal features. Unrelated control examples helped flag questions broad enough to make everything look relevant.

**Check the surroundings.** For visual work I used a [second review](../agent-kit/bin/second-look) with phone and desktop views. For code I liked a short failing case, a fix and the same case passing. For a numerical goal the [hillclimb script](../agent-kit/bin/hillclimb) made the score explicit.

## What I would set up differently

Keep working source outside disposable caches. Keep generated builds in their own directory. Give background services an off switch and test it before depending on them. Check who owns the files created by a second login. Verify that a public snapshot really contains the work you want to recover.

The [workflow reference](WORKFLOW.md) covers the mechanics. The [architecture notes](ARCHITECTURE.md) map them to the terminal. The local accounts, live messages, personal configuration and recordings are outside this example.
