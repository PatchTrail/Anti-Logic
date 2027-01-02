#include <cmath>
#include "signalsmith-stretch.h"

// Returns 1 on success and 0 if it could not be done (too short, or out of memory).
extern "C" int daw_stretch_run(const float *in_l, const float *in_r, int in_frames, float *out_l, float *out_r,
                               int out_frames, float sample_rate, float semitones) {
    try {
        signalsmith::stretch::SignalsmithStretch<float> stretch(1); // fixed seed: the same result every time
        stretch.presetDefault(2, sample_rate);
        if (semitones != 0) {
            stretch.setTransposeSemitones(semitones, 8000 / sample_rate);
            stretch.setFormantFactor(1, true); // keep the character of a voice
        }
        const float *inputs[2] = {in_l, in_r};
        float *outputs[2] = {out_l, out_r};
        return stretch.exact(inputs, in_frames, outputs, out_frames) ? 1 : 0;
    } catch (...) {
        return 0;
    }
}
