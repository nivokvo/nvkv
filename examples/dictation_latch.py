"""Offline model of the dictation toggle. No keyboard, audio or clipboard access.

Feed events in order. A scheduled restart must carry the generation returned
when capture closed. The caller waits for paste completion or a timeout.
"""
from dataclasses import dataclass


@dataclass
class Latch:
    phase: str = "idle"
    generation: int = 0
    fast_closes: int = 0

    def stop(self):
        release = self.phase == "holding"
        self.phase = "idle"
        self.fast_closes = 0
        self.generation += 1
        return "release" if release else "none"

    def tap(self):
        if self.phase != "idle":
            return self.stop()
        self.generation += 1
        self.phase = "holding"
        return "hold"

    def closed(self, seconds):
        if self.phase != "holding":
            return "none", None
        self.fast_closes = self.fast_closes + 1 if seconds < 4 else 0
        if self.fast_closes >= 2:
            return self.stop(), None
        self.phase = "waiting"
        self.generation += 1
        return "release", self.generation

    def resume(self, ticket):
        if self.phase != "waiting" or ticket != self.generation:
            return "none"
        self.phase = "holding"
        return "hold"


if __name__ == "__main__":
    latch = Latch()
    assert latch.tap() == "hold"
    action, old = latch.closed(110)
    assert action == "release"
    assert latch.stop() == "none"
    assert latch.tap() == "hold"
    action, new = latch.closed(3)
    assert action == "release"
    assert latch.resume(old) == "none"  # stale callback from another recording
    assert latch.resume(new) == "hold"
    assert latch.resume(new) == "none"  # timeout after successful paste
    assert latch.closed(2) == ("release", None)  # two early ends break the loop
    assert latch.phase == "idle"
    print("OK: stale restart ignored, duplicate ignored, early-close loop stopped")
