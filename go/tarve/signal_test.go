package tarve

import (
	"errors"
	"fmt"
	"strings"
	"testing"
	"time"
)

func TestEffectThatWritesWhatItReadRunsAgainAfterItsRun(t *testing.T) {
	count := NewSignal(0)
	runs := 0
	stop := Effect(func() func() {
		runs++
		if count.Get() < 3 {
			count.Set(count.Get() + 1)
		}
		return nil
	})
	if count.Peek() != 3 || runs != 4 {
		t.Fatalf("after creation: count %d, runs %d", count.Peek(), runs)
	}
	count.Set(0)
	if count.Peek() != 3 || runs != 8 {
		t.Fatalf("after a change: count %d, runs %d", count.Peek(), runs)
	}
	stop()
}

func TestEffectThatKeepsChangingWhatItReadsFailsWhenCreated(t *testing.T) {
	count := NewSignal(0)
	runs := 0
	r, panicked := capture(func() {
		Effect(func() func() {
			runs++
			count.Set(count.Get() + 1)
			return nil
		})
	})
	if !panicked || !strings.Contains(fmt.Sprint(r), "kept changing") {
		t.Fatalf("created without failing: %v", r)
	}
	after := runs
	count.Set(0)
	if runs != after {
		t.Fatal("the failed effect still runs")
	}
}

func TestEffectThatDisposesItselfWhileItRuns(t *testing.T) {
	count := NewSignal(0)
	var log []string
	var stop func()
	stop = Effect(func() func() {
		seen := count.Get()
		log = append(log, fmt.Sprint("run ", seen))
		if seen == 1 {
			stop()
		}
		OnCleanup(func() { log = append(log, fmt.Sprint("cleanup ", seen)) })
		return func() { log = append(log, fmt.Sprint("returned cleanup ", seen)) }
	})
	count.Set(1)
	count.Set(2)
	expectLog(t, log, "run 0", "returned cleanup 0", "cleanup 0", "run 1", "returned cleanup 1", "cleanup 1")
}

func TestEffectMadeWhileAComputedComputesEndsWithTheComputation(t *testing.T) {
	source, other := NewSignal(0), NewSignal(0)
	var log []string
	derived := NewComputed(func() int {
		round := source.Get()
		Effect(func() func() {
			log = append(log, fmt.Sprintf("inner %d:%d", round, other.Get()))
			return func() { log = append(log, fmt.Sprintf("inner cleanup %d", round)) }
		})
		return round
	})
	if derived.Get() != 0 {
		t.Fatal("first value")
	}
	source.Set(1)
	if derived.Get() != 1 {
		t.Fatal("second value")
	}
	other.Set(1)
	expectLog(t, log, "inner 0:0", "inner cleanup 0", "inner 1:0", "inner cleanup 1", "inner 1:1")
}

func TestComputedOnAFailedComputedIgnoresOtherWrites(t *testing.T) {
	fails, unrelated := NewSignal(true), NewSignal(0)
	broken := NewComputed(func() int {
		if fails.Get() {
			panic(errors.New("broken"))
		}
		return 1
	})
	runs := 0
	safe := NewComputed(func() (v int) {
		runs++
		if _, panicked := capture(func() { v = broken.Get() }); panicked {
			return 0
		}
		return v
	})
	if v := safe.Get(); v != 0 || runs != 1 {
		t.Fatalf("first: %d after %d runs", v, runs)
	}
	unrelated.Set(1)
	if v := safe.Get(); v != 0 || runs != 1 {
		t.Fatalf("after an unrelated write: %d after %d runs", v, runs)
	}
	fails.Set(false)
	if v := safe.Get(); v != 1 || runs != 2 {
		t.Fatalf("after the source changed: %d after %d runs", v, runs)
	}
}

func TestTrackingTimeGrowsLinearlyWithSources(t *testing.T) {
	recompute := func(count int) time.Duration {
		sources := make([]*Signal[int], count)
		for i := range sources {
			sources[i] = NewSignal(i)
		}
		total := NewComputed(func() int {
			sum := 0
			for _, s := range sources {
				sum += s.Get()
			}
			return sum
		})
		stop := Effect(func() func() { total.Get(); return nil })
		defer stop()
		// Sets are timed in batches long enough for a coarse clock (Windows ticks in about 0.5 ms).
		best, set := time.Duration(1<<62), 0
		for batch := 0; batch < 3; batch++ {
			sets, start := 0, time.Now()
			for time.Since(start) < 20*time.Millisecond {
				set++
				sets++
				sources[set%count].Set(-set)
			}
			best = min(best, time.Since(start)/time.Duration(sets))
		}
		return best
	}
	recompute(2000)
	// 16 times the sources: about 16 times the time when linear, 256 when quadratic.
	if ratio := float64(recompute(32000)) / float64(recompute(2000)); ratio >= 64 {
		t.Fatalf("32000 sources took %.0f times as long as 2000", ratio)
	}
}

func TestSignalSetComparesStructsHoldingUncomparableValues(t *testing.T) {
	type holder struct{ value any }
	held := NewSignal(holder{[]int{1}})
	runs := 0
	stop := Effect(func() func() { held.Get(); runs++; return nil })
	defer stop()
	if r, panicked := capture(func() { held.Set(holder{[]int{1}}) }); panicked {
		t.Fatalf("Set panicked: %v", r)
	}
	if runs != 2 {
		t.Fatalf("the effect ran %d times", runs)
	}
	// The slice is compared by identity: the value set again is the same one.
	held.Set(held.Peek())
	if runs != 2 {
		t.Fatalf("setting the same value ran the effect: %d runs", runs)
	}
}

func TestSignalSetTellsClosuresOfOneFuncLiteralApart(t *testing.T) {
	closure := func(n int) func() int { return func() int { return n } }
	bare := NewSignal(closure(1))
	bare.Set(closure(2))
	if got := bare.Peek()(); got != 2 {
		t.Fatalf("another closure set over a func was dropped: it returns %d", got)
	}

	type holder struct {
		Exported func() int
		held     any
	}
	value := NewSignal(holder{closure(1), closure(1)})
	runs := 0
	stop := Effect(func() func() { value.Get(); runs++; return nil })
	defer stop()
	value.Set(holder{closure(2), value.Peek().held})
	if got := value.Peek().Exported(); got != 2 || runs != 2 {
		t.Fatalf("a struct holding another closure: it returns %d, the effect ran %d times", got, runs)
	}
	value.Set(holder{value.Peek().Exported, closure(3)})
	if got := value.Peek().held.(func() int)(); got != 3 || runs != 3 {
		t.Fatalf("a struct holding another closure in an unexported interface field: it returns %d, the effect ran %d times", got, runs)
	}
	value.Set(value.Peek())
	if runs != 3 {
		t.Fatalf("setting the same closures again ran the effect: %d runs", runs)
	}
}

func TestEffectThatStartsLoopingOnALaterWriteStopsAfter100Runs(t *testing.T) {
	mode, count := NewSignal(false), NewSignal(0)
	runs := 0
	Effect(func() func() {
		runs++
		if v := count.Get(); mode.Get() {
			count.Set(v + 1)
		}
		return nil
	})
	runs = 0
	r, panicked := capture(func() { mode.Set(true) })
	if !panicked || fmt.Sprint(r) != "tarve: an effect kept changing the signals it reads for 100 runs" || runs != 100 {
		t.Fatalf("the writer got %v after %d runs", r, runs)
	}
	mode.Set(false)
	count.Set(0)
	if runs != 100 {
		t.Fatalf("the stopped effect ran again: %d runs", runs)
	}
}
