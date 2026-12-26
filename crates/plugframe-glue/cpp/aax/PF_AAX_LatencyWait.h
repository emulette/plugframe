// When the processor takes a new latency: as the host answers that it accounts for it, or without an answer, which a
// host whose delay compensation is off never gives.

#pragma once

#include <atomic>

/// How many ticks of the notices' timer an answer is waited for: two seconds at its period of 20 ms (plugframe's
/// NOTICE_PERIOD), more where the system's timer is coarser. Long enough for a host that answers late, as during
/// playback; an answer later still only makes the processor again.
constexpr int cPF_LatencyAnswerTicks = 100;

/// Whether the host compensates delays, as far as it said or showed, and how long an answer is still waited for. Tick is
/// the timer's; the other calls come on any thread.
class PF_AAX_LatencyWait
{
public:
	/// The host is about to be asked for a latency, which it may answer within the call.
	void Ask() { mTicks.store(mCompensates.load() ? cPF_LatencyAnswerTicks : cNextTick); }

	/// The processor is to take a latency the host accounts for already, and so gives no answer to.
	void Take() { mTicks.store(cNextTick); }

	/// The host answered, upon which the caller makes the processor again.
	void Answer()
	{
		mTicks.store(0);
		mCompensates.store(true);
	}

	/// The processor was just made with the latency.
	void Settle() { mTicks.store(0); }

	/// The host said whether it compensates delays. An answer awaited as it stops does not come.
	void SetCompensates(bool compensates)
	{
		mCompensates.store(compensates);
		int ticks = mTicks.load();
		while (!compensates && ticks > 0 && !mTicks.compare_exchange_weak(ticks, cNextTick))
		{
		}
	}

	/// Counts a tick; whether the caller is to make the processor again. A host that left an answer out is taken to
	/// compensate no delays until it answers or says otherwise.
	bool Tick()
	{
		int ticks = mTicks.load();
		// A wait another thread changes meanwhile, as an answer does, is left to the next tick.
		if (ticks == 0 || !mTicks.compare_exchange_strong(ticks, ticks > 0 ? ticks - 1 : 0) || ticks > 1)
			return false;
		if (ticks == 1)
			mCompensates.store(false);
		return true;
	}

private:
	/// The processor is to be made again at the next tick, no answer awaited.
	static constexpr int cNextTick = -1;

	/// True until the host says or shows otherwise: it says so only as it changes.
	std::atomic<bool> mCompensates{ true };
	/// The ticks left to wait for an answer, or cNextTick; 0 for nothing to wait for.
	std::atomic<int> mTicks{ 0 };
};
