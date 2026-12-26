// Written by gen_forwarder.py beside it, from plugframe.h and plugframe_au.h; edit that, not this.

struct PfImage {
	void* library;
	unsigned generation;
	// plugframe's plugframe_hot_reload_notice_1, which takes the library's status.
	void (*notice)(uint32_t generation, const char* refusal);
	void (*plugframe_glue_abi_21)();
	uint32_t (*plugframe_layouts)(uint32_t* layouts, uint32_t capacity);
	uint32_t (*plugframe_buses)(uint32_t* inputs, uint32_t* outputs, uint32_t capacity);
	uint32_t (*plugframe_shape)();
	uint32_t (*plugframe_layout_channels)(uint32_t layout);
	uint32_t (*plugframe_au_tags)(uint32_t layout, uint32_t* tags, uint32_t capacity);
	uint32_t (*plugframe_au_layout)(const uint32_t* labels, uint32_t count, uint32_t* order);
	uint32_t (*plugframe_aax_stem)(uint32_t layout);
	uint32_t (*plugframe_aax_layout)(uint32_t stem, uint32_t* order);
	PfPlugin* (*plugframe_new)(const char* format, uint32_t kind);
	void (*plugframe_free)(PfPlugin* plugin);
	bool (*plugframe_gain_reduction_meter)();
	bool (*plugframe_sidechain)();
	bool (*plugframe_processor_per_channel)();
	bool (*plugframe_requests_transport)();
	uint32_t (*plugframe_aux_buses)(bool input, uint32_t* layouts, uint32_t capacity);
	bool (*plugframe_aux_name)(bool input, uint32_t index, char* buffer, size_t capacity);
	uint32_t (*plugframe_midi_outputs)();
	bool (*plugframe_midi_output_name)(uint32_t index, char* buffer, size_t capacity);
	uint32_t (*plugframe_meter_count)();
	bool (*plugframe_meter)(uint32_t index, PfMeter* shown, char* buffer, size_t capacity);
	uint32_t (*plugframe_parameter_count)(const PfPlugin* plugin);
	PfParameterInfo (*plugframe_parameter_info)(const PfPlugin* plugin, uint32_t index);
	bool (*plugframe_parameter_label)(const PfPlugin* plugin, uint32_t index, uint32_t kind, char* buffer, size_t capacity);
	uint32_t (*plugframe_replaced_parameter)(const PfPlugin* plugin, const char* id);
	uint32_t (*plugframe_parameter_dependents)(const PfPlugin* plugin, uint32_t index, uint32_t* ids, uint32_t capacity);
	uint32_t (*plugframe_overview)(const PfPlugin* plugin, uint32_t* ids, uint32_t capacity);
	uint32_t (*plugframe_parameter_group)(const PfPlugin* plugin, uint32_t index);
	bool (*plugframe_group_name)(const PfPlugin* plugin, uint32_t group, char* buffer, size_t capacity);
	uint32_t (*plugframe_aax_pages)(const PfPlugin* plugin, uint32_t size, uint32_t* slots, uint32_t capacity);
	uint32_t (*plugframe_preset_count)(const PfPlugin* plugin);
	bool (*plugframe_preset_name)(const PfPlugin* plugin, uint32_t index, char* buffer, size_t capacity);
	bool (*plugframe_apply_preset)(const PfPlugin* plugin, uint32_t index);
	bool (*plugframe_parameter_text)(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity);
	bool (*plugframe_parameter_text_with_unit)(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity);
	bool (*plugframe_parameter_parse)(const PfPlugin* plugin, uint32_t index, const char* text, double* value);
	double (*plugframe_parameter_value)(const PfPlugin* plugin, uint32_t index);
	bool (*plugframe_set_parameter_at)(const PfPlugin* plugin, uint32_t index, double value, uint32_t frame);
	double (*plugframe_parameter_normalized)(const PfPlugin* plugin, uint32_t index);
	double (*plugframe_parameter_to_normalized)(const PfPlugin* plugin, uint32_t index, double value);
	double (*plugframe_parameter_to_plain)(const PfPlugin* plugin, uint32_t index, double value);
	bool (*plugframe_set_normalized)(const PfPlugin* plugin, uint32_t index, double value, bool check_latency);
	void (*plugframe_set_bypass)(const PfPlugin* plugin, bool bypassed);
	void (*plugframe_refuse_bypass)(const PfPlugin* plugin);
	void (*plugframe_keep_change)(const PfPlugin* plugin, uint32_t index, double value, int64_t state);
	bool (*plugframe_take_change)(const PfPlugin* plugin, uint32_t index, int64_t state, double* value);
	void (*plugframe_set_edits)(const PfPlugin* plugin, PfEdits edits);
	void (*plugframe_host_connected)(const PfPlugin* plugin);
	void (*plugframe_take_edits)(const PfPlugin* plugin);
	void (*plugframe_call_main_thread)(const PfPlugin* plugin);
	bool (*plugframe_prepare)(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output, uint32_t key, uint32_t max_frames);
	bool (*plugframe_prepare_per_channel)(const PfPlugin* plugin, double sample_rate, uint32_t channels, uint32_t key, uint32_t max_frames);
	uint32_t (*plugframe_layout)(const PfPlugin* plugin);
	uint32_t (*plugframe_input_layout)(const PfPlugin* plugin);
	uint32_t (*plugframe_layout_of)(const PfPlugin* plugin, uint32_t channels);
	void (*plugframe_stop)(const PfPlugin* plugin);
	bool (*plugframe_restart)(const PfPlugin* plugin);
	bool (*plugframe_restart_for_latency)(const PfPlugin* plugin);
	void (*plugframe_reset)(const PfPlugin* plugin);
	void (*plugframe_set_offline)(const PfPlugin* plugin, bool offline);
	bool (*plugframe_switch_offline)(const PfPlugin* plugin, bool offline);
	void (*plugframe_set_track)(const PfPlugin* plugin, const char* name, const char* instance_name, uint64_t instance_group, bool on_main_thread);
	void (*plugframe_set_host)(const PfPlugin* plugin, const char* name, const char* version, bool on_main_thread);
	void (*plugframe_set_host_language)(const PfPlugin* plugin, const char* language, bool on_main_thread);
	void (*plugframe_set_project_path)(const PfPlugin* plugin, const char* path, bool on_main_thread);
	void (*plugframe_tell_deferred)(const PfPlugin* plugin);
	void (*plugframe_set_role)(const PfPlugin* plugin, uint32_t role);
	bool (*plugframe_process)(const PfPlugin* plugin, const float* const* inputs, uint32_t input_channels, float* const* outputs, uint32_t output_channels, uint32_t frames, const float* const* key, uint32_t key_channels, const float* const* const* aux_inputs, uint32_t aux_input_count, float* const* const* aux_outputs, uint32_t aux_output_count, PfTransport transport);
	bool (*plugframe_push_midi)(const PfPlugin* plugin, uint32_t offset, const uint8_t* data, size_t len);
	uint32_t (*plugframe_start_note)(const PfPlugin* plugin, uint32_t offset, uint32_t channel, double pitch, double velocity);
	uint32_t (*plugframe_stop_note)(const PfPlugin* plugin, uint32_t offset, uint32_t id);
	void (*plugframe_output_midi)(const PfPlugin* plugin, uint32_t output, PfMidiSender sender);
	void (*plugframe_push_packets)(const PfPlugin* plugin, uint32_t offset, const uint32_t* words, size_t count);
	uint32_t (*plugframe_au_midi_mappings)(const PfPlugin* plugin, PfMidiMapping* mappings, uint32_t capacity);
	bool (*plugframe_au_change_midi_mappings)(const PfPlugin* plugin, uint32_t how, const PfMidiMapping* mappings, size_t count);
	bool (*plugframe_au_learn_midi_mapping)(const PfPlugin* plugin, const PfMidiMapping* mapping);
	bool (*plugframe_au_learned_midi_mapping)(const PfPlugin* plugin, PfMidiMapping* mapping);
	bool (*plugframe_au_take_learned)(const PfPlugin* plugin);
	uint32_t (*plugframe_au_take_moved)(const PfPlugin* plugin, uint32_t* indices, uint32_t capacity);
	void (*plugframe_output_packets)(const PfPlugin* plugin, uint32_t output, bool midi_2_0, PfPacketSender sender);
	float (*plugframe_gain_reduction_level)(const PfPlugin* plugin);
	void (*plugframe_meter_levels)(const PfPlugin* plugin, float* levels, uint32_t count);
	bool (*plugframe_curve)(const PfPlugin* plugin, uint32_t kind, PfCurve* curve);
	void (*plugframe_set_curve_parameter)(const PfPlugin* plugin, uint32_t index, double value);
	bool (*plugframe_curve_values)(const PfPlugin* plugin, uint32_t kind, const float* inputs, float* values, uint32_t count);
	bool (*plugframe_equalizer_band)(const PfPlugin* plugin, uint32_t index, uint32_t* kind, uint32_t* state);
	bool (*plugframe_frequency_response)(const PfPlugin* plugin, PfResponseBin* bins, uint32_t count);
	uint32_t (*plugframe_latency)(const PfPlugin* plugin);
	bool (*plugframe_update_latency)(const PfPlugin* plugin);
	uint32_t (*plugframe_latency_at)(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output);
	int64_t (*plugframe_tail)(const PfPlugin* plugin);
	int64_t (*plugframe_tail_at)(const PfPlugin* plugin, double sample_rate, uint32_t layout);
	uint32_t (*plugframe_head_at)(const PfPlugin* plugin, double sample_rate, uint32_t layout);
	bool (*plugframe_update_tail)(const PfPlugin* plugin);
	double (*plugframe_noise_floor)(const PfPlugin* plugin);
	uint32_t (*plugframe_take_notices)(const PfPlugin* plugin);
	bool (*plugframe_given_aux_name)(const PfPlugin* plugin, bool input, uint32_t index, char* buffer, size_t capacity);
	PfTimer* (*plugframe_timer_start)(void* context, void (*tick)(void* context));
	void (*plugframe_timer_stop)(PfTimer* timer);
	PfBytes (*plugframe_save)(const PfPlugin* plugin, bool preset);
	void (*plugframe_bytes_free)(PfBytes bytes);
	uint32_t (*plugframe_restore)(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset);
	uint32_t (*plugframe_restore_known)(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset);
	bool (*plugframe_matches_as_preset)(const PfPlugin* plugin, const uint8_t* data, size_t len);
	void (*plugframe_analysis_run)(const PfPlugin* plugin);
	bool (*plugframe_analysis_begin)(const PfPlugin* plugin, double sample_rate, uint32_t layout);
	void (*plugframe_analysis_add)(const PfPlugin* plugin, const float* const* inputs, uint32_t channels, uint32_t frames);
	void (*plugframe_analysis_end)(const PfPlugin* plugin);
	void (*plugframe_analysis_end_run)(const PfPlugin* plugin);
	void (*plugframe_set_preview)(const PfPlugin* plugin, bool previewing, bool analysis);
	bool (*plugframe_render_begin)(const PfPlugin* plugin, double sample_rate, uint32_t layout, uint32_t max_frames, uint32_t ahead, bool scan);
	uint32_t (*plugframe_render)(const PfPlugin* plugin, PfClipReader reader, float* const* outputs, uint32_t channels, bool keyed, int64_t location, uint32_t frames);
	bool (*plugframe_has_editor)(const PfPlugin* plugin);
	PfSize (*plugframe_editor_size)(const PfPlugin* plugin);
	PfSize (*plugframe_editor_least_size)(const PfPlugin* plugin);
	PfEditor* (*plugframe_editor_open)(const PfPlugin* plugin, void* parent, PfEditorHost host);
	void (*plugframe_editor_set_scale)(PfEditor* editor, double scale);
	void (*plugframe_editor_close)(PfEditor* editor);
#if defined(__APPLE__)
	PfCocoaView (*plugframe_au_cocoa_view)();
#endif
#if defined(__APPLE__)
	void (*plugframe_au_take_edits)(const PfPlugin* plugin, void* unit, void* context, bool (*alive)(void* context));
#endif
#if defined(__APPLE__)
	void (*plugframe_au_call_main_thread)(const PfPlugin* plugin, void* unit);
#endif
#if defined(__APPLE__)
	void (*plugframe_au_unit_gone)(const PfPlugin* plugin);
#endif
#if defined(__APPLE__)
	bool (*plugframe_au_gesture_open)(const PfPlugin* plugin);
#endif
};

static void PF_ResolveImage(PfImage& image)
{
	image.notice = reinterpret_cast<void (*)(uint32_t, const char*)>(PF_Symbol(image.library, "plugframe_hot_reload_notice_1"));
	image.plugframe_glue_abi_21 = reinterpret_cast<void (*)()>(PF_Symbol(image.library, "plugframe_glue_abi_21"));
	image.plugframe_layouts = reinterpret_cast<uint32_t (*)(uint32_t* layouts, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_layouts"));
	image.plugframe_buses = reinterpret_cast<uint32_t (*)(uint32_t* inputs, uint32_t* outputs, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_buses"));
	image.plugframe_shape = reinterpret_cast<uint32_t (*)()>(PF_Symbol(image.library, "plugframe_shape"));
	image.plugframe_layout_channels = reinterpret_cast<uint32_t (*)(uint32_t layout)>(PF_Symbol(image.library, "plugframe_layout_channels"));
	image.plugframe_au_tags = reinterpret_cast<uint32_t (*)(uint32_t layout, uint32_t* tags, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_au_tags"));
	image.plugframe_au_layout = reinterpret_cast<uint32_t (*)(const uint32_t* labels, uint32_t count, uint32_t* order)>(PF_Symbol(image.library, "plugframe_au_layout"));
	image.plugframe_aax_stem = reinterpret_cast<uint32_t (*)(uint32_t layout)>(PF_Symbol(image.library, "plugframe_aax_stem"));
	image.plugframe_aax_layout = reinterpret_cast<uint32_t (*)(uint32_t stem, uint32_t* order)>(PF_Symbol(image.library, "plugframe_aax_layout"));
	image.plugframe_new = reinterpret_cast<PfPlugin* (*)(const char* format, uint32_t kind)>(PF_Symbol(image.library, "plugframe_new"));
	image.plugframe_free = reinterpret_cast<void (*)(PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_free"));
	image.plugframe_gain_reduction_meter = reinterpret_cast<bool (*)()>(PF_Symbol(image.library, "plugframe_gain_reduction_meter"));
	image.plugframe_sidechain = reinterpret_cast<bool (*)()>(PF_Symbol(image.library, "plugframe_sidechain"));
	image.plugframe_processor_per_channel = reinterpret_cast<bool (*)()>(PF_Symbol(image.library, "plugframe_processor_per_channel"));
	image.plugframe_requests_transport = reinterpret_cast<bool (*)()>(PF_Symbol(image.library, "plugframe_requests_transport"));
	image.plugframe_aux_buses = reinterpret_cast<uint32_t (*)(bool input, uint32_t* layouts, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_aux_buses"));
	image.plugframe_aux_name = reinterpret_cast<bool (*)(bool input, uint32_t index, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_aux_name"));
	image.plugframe_midi_outputs = reinterpret_cast<uint32_t (*)()>(PF_Symbol(image.library, "plugframe_midi_outputs"));
	image.plugframe_midi_output_name = reinterpret_cast<bool (*)(uint32_t index, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_midi_output_name"));
	image.plugframe_meter_count = reinterpret_cast<uint32_t (*)()>(PF_Symbol(image.library, "plugframe_meter_count"));
	image.plugframe_meter = reinterpret_cast<bool (*)(uint32_t index, PfMeter* shown, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_meter"));
	image.plugframe_parameter_count = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_parameter_count"));
	image.plugframe_parameter_info = reinterpret_cast<PfParameterInfo (*)(const PfPlugin* plugin, uint32_t index)>(PF_Symbol(image.library, "plugframe_parameter_info"));
	image.plugframe_parameter_label = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, uint32_t kind, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_parameter_label"));
	image.plugframe_replaced_parameter = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, const char* id)>(PF_Symbol(image.library, "plugframe_replaced_parameter"));
	image.plugframe_parameter_dependents = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t index, uint32_t* ids, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_parameter_dependents"));
	image.plugframe_overview = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t* ids, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_overview"));
	image.plugframe_parameter_group = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t index)>(PF_Symbol(image.library, "plugframe_parameter_group"));
	image.plugframe_group_name = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t group, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_group_name"));
	image.plugframe_aax_pages = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t size, uint32_t* slots, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_aax_pages"));
	image.plugframe_preset_count = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_preset_count"));
	image.plugframe_preset_name = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_preset_name"));
	image.plugframe_apply_preset = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index)>(PF_Symbol(image.library, "plugframe_apply_preset"));
	image.plugframe_parameter_text = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_parameter_text"));
	image.plugframe_parameter_text_with_unit = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_parameter_text_with_unit"));
	image.plugframe_parameter_parse = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, const char* text, double* value)>(PF_Symbol(image.library, "plugframe_parameter_parse"));
	image.plugframe_parameter_value = reinterpret_cast<double (*)(const PfPlugin* plugin, uint32_t index)>(PF_Symbol(image.library, "plugframe_parameter_value"));
	image.plugframe_set_parameter_at = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, double value, uint32_t frame)>(PF_Symbol(image.library, "plugframe_set_parameter_at"));
	image.plugframe_parameter_normalized = reinterpret_cast<double (*)(const PfPlugin* plugin, uint32_t index)>(PF_Symbol(image.library, "plugframe_parameter_normalized"));
	image.plugframe_parameter_to_normalized = reinterpret_cast<double (*)(const PfPlugin* plugin, uint32_t index, double value)>(PF_Symbol(image.library, "plugframe_parameter_to_normalized"));
	image.plugframe_parameter_to_plain = reinterpret_cast<double (*)(const PfPlugin* plugin, uint32_t index, double value)>(PF_Symbol(image.library, "plugframe_parameter_to_plain"));
	image.plugframe_set_normalized = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, double value, bool check_latency)>(PF_Symbol(image.library, "plugframe_set_normalized"));
	image.plugframe_set_bypass = reinterpret_cast<void (*)(const PfPlugin* plugin, bool bypassed)>(PF_Symbol(image.library, "plugframe_set_bypass"));
	image.plugframe_refuse_bypass = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_refuse_bypass"));
	image.plugframe_keep_change = reinterpret_cast<void (*)(const PfPlugin* plugin, uint32_t index, double value, int64_t state)>(PF_Symbol(image.library, "plugframe_keep_change"));
	image.plugframe_take_change = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, int64_t state, double* value)>(PF_Symbol(image.library, "plugframe_take_change"));
	image.plugframe_set_edits = reinterpret_cast<void (*)(const PfPlugin* plugin, PfEdits edits)>(PF_Symbol(image.library, "plugframe_set_edits"));
	image.plugframe_host_connected = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_host_connected"));
	image.plugframe_take_edits = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_take_edits"));
	image.plugframe_call_main_thread = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_call_main_thread"));
	image.plugframe_prepare = reinterpret_cast<bool (*)(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output, uint32_t key, uint32_t max_frames)>(PF_Symbol(image.library, "plugframe_prepare"));
	image.plugframe_prepare_per_channel = reinterpret_cast<bool (*)(const PfPlugin* plugin, double sample_rate, uint32_t channels, uint32_t key, uint32_t max_frames)>(PF_Symbol(image.library, "plugframe_prepare_per_channel"));
	image.plugframe_layout = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_layout"));
	image.plugframe_input_layout = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_input_layout"));
	image.plugframe_layout_of = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t channels)>(PF_Symbol(image.library, "plugframe_layout_of"));
	image.plugframe_stop = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_stop"));
	image.plugframe_restart = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_restart"));
	image.plugframe_restart_for_latency = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_restart_for_latency"));
	image.plugframe_reset = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_reset"));
	image.plugframe_set_offline = reinterpret_cast<void (*)(const PfPlugin* plugin, bool offline)>(PF_Symbol(image.library, "plugframe_set_offline"));
	image.plugframe_switch_offline = reinterpret_cast<bool (*)(const PfPlugin* plugin, bool offline)>(PF_Symbol(image.library, "plugframe_switch_offline"));
	image.plugframe_set_track = reinterpret_cast<void (*)(const PfPlugin* plugin, const char* name, const char* instance_name, uint64_t instance_group, bool on_main_thread)>(PF_Symbol(image.library, "plugframe_set_track"));
	image.plugframe_set_host = reinterpret_cast<void (*)(const PfPlugin* plugin, const char* name, const char* version, bool on_main_thread)>(PF_Symbol(image.library, "plugframe_set_host"));
	image.plugframe_set_host_language = reinterpret_cast<void (*)(const PfPlugin* plugin, const char* language, bool on_main_thread)>(PF_Symbol(image.library, "plugframe_set_host_language"));
	image.plugframe_set_project_path = reinterpret_cast<void (*)(const PfPlugin* plugin, const char* path, bool on_main_thread)>(PF_Symbol(image.library, "plugframe_set_project_path"));
	image.plugframe_tell_deferred = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_tell_deferred"));
	image.plugframe_set_role = reinterpret_cast<void (*)(const PfPlugin* plugin, uint32_t role)>(PF_Symbol(image.library, "plugframe_set_role"));
	image.plugframe_process = reinterpret_cast<bool (*)(const PfPlugin* plugin, const float* const* inputs, uint32_t input_channels, float* const* outputs, uint32_t output_channels, uint32_t frames, const float* const* key, uint32_t key_channels, const float* const* const* aux_inputs, uint32_t aux_input_count, float* const* const* aux_outputs, uint32_t aux_output_count, PfTransport transport)>(PF_Symbol(image.library, "plugframe_process"));
	image.plugframe_push_midi = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t offset, const uint8_t* data, size_t len)>(PF_Symbol(image.library, "plugframe_push_midi"));
	image.plugframe_start_note = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t offset, uint32_t channel, double pitch, double velocity)>(PF_Symbol(image.library, "plugframe_start_note"));
	image.plugframe_stop_note = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t offset, uint32_t id)>(PF_Symbol(image.library, "plugframe_stop_note"));
	image.plugframe_output_midi = reinterpret_cast<void (*)(const PfPlugin* plugin, uint32_t output, PfMidiSender sender)>(PF_Symbol(image.library, "plugframe_output_midi"));
	image.plugframe_push_packets = reinterpret_cast<void (*)(const PfPlugin* plugin, uint32_t offset, const uint32_t* words, size_t count)>(PF_Symbol(image.library, "plugframe_push_packets"));
	image.plugframe_au_midi_mappings = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, PfMidiMapping* mappings, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_au_midi_mappings"));
	image.plugframe_au_change_midi_mappings = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t how, const PfMidiMapping* mappings, size_t count)>(PF_Symbol(image.library, "plugframe_au_change_midi_mappings"));
	image.plugframe_au_learn_midi_mapping = reinterpret_cast<bool (*)(const PfPlugin* plugin, const PfMidiMapping* mapping)>(PF_Symbol(image.library, "plugframe_au_learn_midi_mapping"));
	image.plugframe_au_learned_midi_mapping = reinterpret_cast<bool (*)(const PfPlugin* plugin, PfMidiMapping* mapping)>(PF_Symbol(image.library, "plugframe_au_learned_midi_mapping"));
	image.plugframe_au_take_learned = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_au_take_learned"));
	image.plugframe_au_take_moved = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, uint32_t* indices, uint32_t capacity)>(PF_Symbol(image.library, "plugframe_au_take_moved"));
	image.plugframe_output_packets = reinterpret_cast<void (*)(const PfPlugin* plugin, uint32_t output, bool midi_2_0, PfPacketSender sender)>(PF_Symbol(image.library, "plugframe_output_packets"));
	image.plugframe_gain_reduction_level = reinterpret_cast<float (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_gain_reduction_level"));
	image.plugframe_meter_levels = reinterpret_cast<void (*)(const PfPlugin* plugin, float* levels, uint32_t count)>(PF_Symbol(image.library, "plugframe_meter_levels"));
	image.plugframe_curve = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t kind, PfCurve* curve)>(PF_Symbol(image.library, "plugframe_curve"));
	image.plugframe_set_curve_parameter = reinterpret_cast<void (*)(const PfPlugin* plugin, uint32_t index, double value)>(PF_Symbol(image.library, "plugframe_set_curve_parameter"));
	image.plugframe_curve_values = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t kind, const float* inputs, float* values, uint32_t count)>(PF_Symbol(image.library, "plugframe_curve_values"));
	image.plugframe_equalizer_band = reinterpret_cast<bool (*)(const PfPlugin* plugin, uint32_t index, uint32_t* kind, uint32_t* state)>(PF_Symbol(image.library, "plugframe_equalizer_band"));
	image.plugframe_frequency_response = reinterpret_cast<bool (*)(const PfPlugin* plugin, PfResponseBin* bins, uint32_t count)>(PF_Symbol(image.library, "plugframe_frequency_response"));
	image.plugframe_latency = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_latency"));
	image.plugframe_update_latency = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_update_latency"));
	image.plugframe_latency_at = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output)>(PF_Symbol(image.library, "plugframe_latency_at"));
	image.plugframe_tail = reinterpret_cast<int64_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_tail"));
	image.plugframe_tail_at = reinterpret_cast<int64_t (*)(const PfPlugin* plugin, double sample_rate, uint32_t layout)>(PF_Symbol(image.library, "plugframe_tail_at"));
	image.plugframe_head_at = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, double sample_rate, uint32_t layout)>(PF_Symbol(image.library, "plugframe_head_at"));
	image.plugframe_update_tail = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_update_tail"));
	image.plugframe_noise_floor = reinterpret_cast<double (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_noise_floor"));
	image.plugframe_take_notices = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_take_notices"));
	image.plugframe_given_aux_name = reinterpret_cast<bool (*)(const PfPlugin* plugin, bool input, uint32_t index, char* buffer, size_t capacity)>(PF_Symbol(image.library, "plugframe_given_aux_name"));
	image.plugframe_timer_start = reinterpret_cast<PfTimer* (*)(void* context, void (*tick)(void* context))>(PF_Symbol(image.library, "plugframe_timer_start"));
	image.plugframe_timer_stop = reinterpret_cast<void (*)(PfTimer* timer)>(PF_Symbol(image.library, "plugframe_timer_stop"));
	image.plugframe_save = reinterpret_cast<PfBytes (*)(const PfPlugin* plugin, bool preset)>(PF_Symbol(image.library, "plugframe_save"));
	image.plugframe_bytes_free = reinterpret_cast<void (*)(PfBytes bytes)>(PF_Symbol(image.library, "plugframe_bytes_free"));
	image.plugframe_restore = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset)>(PF_Symbol(image.library, "plugframe_restore"));
	image.plugframe_restore_known = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset)>(PF_Symbol(image.library, "plugframe_restore_known"));
	image.plugframe_matches_as_preset = reinterpret_cast<bool (*)(const PfPlugin* plugin, const uint8_t* data, size_t len)>(PF_Symbol(image.library, "plugframe_matches_as_preset"));
	image.plugframe_analysis_run = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_analysis_run"));
	image.plugframe_analysis_begin = reinterpret_cast<bool (*)(const PfPlugin* plugin, double sample_rate, uint32_t layout)>(PF_Symbol(image.library, "plugframe_analysis_begin"));
	image.plugframe_analysis_add = reinterpret_cast<void (*)(const PfPlugin* plugin, const float* const* inputs, uint32_t channels, uint32_t frames)>(PF_Symbol(image.library, "plugframe_analysis_add"));
	image.plugframe_analysis_end = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_analysis_end"));
	image.plugframe_analysis_end_run = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_analysis_end_run"));
	image.plugframe_set_preview = reinterpret_cast<void (*)(const PfPlugin* plugin, bool previewing, bool analysis)>(PF_Symbol(image.library, "plugframe_set_preview"));
	image.plugframe_render_begin = reinterpret_cast<bool (*)(const PfPlugin* plugin, double sample_rate, uint32_t layout, uint32_t max_frames, uint32_t ahead, bool scan)>(PF_Symbol(image.library, "plugframe_render_begin"));
	image.plugframe_render = reinterpret_cast<uint32_t (*)(const PfPlugin* plugin, PfClipReader reader, float* const* outputs, uint32_t channels, bool keyed, int64_t location, uint32_t frames)>(PF_Symbol(image.library, "plugframe_render"));
	image.plugframe_has_editor = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_has_editor"));
	image.plugframe_editor_size = reinterpret_cast<PfSize (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_editor_size"));
	image.plugframe_editor_least_size = reinterpret_cast<PfSize (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_editor_least_size"));
	image.plugframe_editor_open = reinterpret_cast<PfEditor* (*)(const PfPlugin* plugin, void* parent, PfEditorHost host)>(PF_Symbol(image.library, "plugframe_editor_open"));
	image.plugframe_editor_set_scale = reinterpret_cast<void (*)(PfEditor* editor, double scale)>(PF_Symbol(image.library, "plugframe_editor_set_scale"));
	image.plugframe_editor_close = reinterpret_cast<void (*)(PfEditor* editor)>(PF_Symbol(image.library, "plugframe_editor_close"));
#if defined(__APPLE__)
	image.plugframe_au_cocoa_view = reinterpret_cast<PfCocoaView (*)()>(PF_Symbol(image.library, "plugframe_au_cocoa_view"));
#endif
#if defined(__APPLE__)
	image.plugframe_au_take_edits = reinterpret_cast<void (*)(const PfPlugin* plugin, void* unit, void* context, bool (*alive)(void* context))>(PF_Symbol(image.library, "plugframe_au_take_edits"));
#endif
#if defined(__APPLE__)
	image.plugframe_au_call_main_thread = reinterpret_cast<void (*)(const PfPlugin* plugin, void* unit)>(PF_Symbol(image.library, "plugframe_au_call_main_thread"));
#endif
#if defined(__APPLE__)
	image.plugframe_au_unit_gone = reinterpret_cast<void (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_au_unit_gone"));
#endif
#if defined(__APPLE__)
	image.plugframe_au_gesture_open = reinterpret_cast<bool (*)(const PfPlugin* plugin)>(PF_Symbol(image.library, "plugframe_au_gesture_open"));
#endif
}

static const char* PF_MissingSymbol(const PfImage& image)
{
	if (!image.notice)
		return "plugframe_hot_reload_notice_1";
	if (!image.plugframe_glue_abi_21)
		return "plugframe_glue_abi_21";
	if (!image.plugframe_layouts)
		return "plugframe_layouts";
	if (!image.plugframe_buses)
		return "plugframe_buses";
	if (!image.plugframe_shape)
		return "plugframe_shape";
	if (!image.plugframe_layout_channels)
		return "plugframe_layout_channels";
	if (!image.plugframe_au_tags)
		return "plugframe_au_tags";
	if (!image.plugframe_au_layout)
		return "plugframe_au_layout";
	if (!image.plugframe_aax_stem)
		return "plugframe_aax_stem";
	if (!image.plugframe_aax_layout)
		return "plugframe_aax_layout";
	if (!image.plugframe_new)
		return "plugframe_new";
	if (!image.plugframe_free)
		return "plugframe_free";
	if (!image.plugframe_gain_reduction_meter)
		return "plugframe_gain_reduction_meter";
	if (!image.plugframe_sidechain)
		return "plugframe_sidechain";
	if (!image.plugframe_processor_per_channel)
		return "plugframe_processor_per_channel";
	if (!image.plugframe_requests_transport)
		return "plugframe_requests_transport";
	if (!image.plugframe_aux_buses)
		return "plugframe_aux_buses";
	if (!image.plugframe_aux_name)
		return "plugframe_aux_name";
	if (!image.plugframe_midi_outputs)
		return "plugframe_midi_outputs";
	if (!image.plugframe_midi_output_name)
		return "plugframe_midi_output_name";
	if (!image.plugframe_meter_count)
		return "plugframe_meter_count";
	if (!image.plugframe_meter)
		return "plugframe_meter";
	if (!image.plugframe_parameter_count)
		return "plugframe_parameter_count";
	if (!image.plugframe_parameter_info)
		return "plugframe_parameter_info";
	if (!image.plugframe_parameter_label)
		return "plugframe_parameter_label";
	if (!image.plugframe_replaced_parameter)
		return "plugframe_replaced_parameter";
	if (!image.plugframe_parameter_dependents)
		return "plugframe_parameter_dependents";
	if (!image.plugframe_overview)
		return "plugframe_overview";
	if (!image.plugframe_parameter_group)
		return "plugframe_parameter_group";
	if (!image.plugframe_group_name)
		return "plugframe_group_name";
	if (!image.plugframe_aax_pages)
		return "plugframe_aax_pages";
	if (!image.plugframe_preset_count)
		return "plugframe_preset_count";
	if (!image.plugframe_preset_name)
		return "plugframe_preset_name";
	if (!image.plugframe_apply_preset)
		return "plugframe_apply_preset";
	if (!image.plugframe_parameter_text)
		return "plugframe_parameter_text";
	if (!image.plugframe_parameter_text_with_unit)
		return "plugframe_parameter_text_with_unit";
	if (!image.plugframe_parameter_parse)
		return "plugframe_parameter_parse";
	if (!image.plugframe_parameter_value)
		return "plugframe_parameter_value";
	if (!image.plugframe_set_parameter_at)
		return "plugframe_set_parameter_at";
	if (!image.plugframe_parameter_normalized)
		return "plugframe_parameter_normalized";
	if (!image.plugframe_parameter_to_normalized)
		return "plugframe_parameter_to_normalized";
	if (!image.plugframe_parameter_to_plain)
		return "plugframe_parameter_to_plain";
	if (!image.plugframe_set_normalized)
		return "plugframe_set_normalized";
	if (!image.plugframe_set_bypass)
		return "plugframe_set_bypass";
	if (!image.plugframe_refuse_bypass)
		return "plugframe_refuse_bypass";
	if (!image.plugframe_keep_change)
		return "plugframe_keep_change";
	if (!image.plugframe_take_change)
		return "plugframe_take_change";
	if (!image.plugframe_set_edits)
		return "plugframe_set_edits";
	if (!image.plugframe_host_connected)
		return "plugframe_host_connected";
	if (!image.plugframe_take_edits)
		return "plugframe_take_edits";
	if (!image.plugframe_call_main_thread)
		return "plugframe_call_main_thread";
	if (!image.plugframe_prepare)
		return "plugframe_prepare";
	if (!image.plugframe_prepare_per_channel)
		return "plugframe_prepare_per_channel";
	if (!image.plugframe_layout)
		return "plugframe_layout";
	if (!image.plugframe_input_layout)
		return "plugframe_input_layout";
	if (!image.plugframe_layout_of)
		return "plugframe_layout_of";
	if (!image.plugframe_stop)
		return "plugframe_stop";
	if (!image.plugframe_restart)
		return "plugframe_restart";
	if (!image.plugframe_restart_for_latency)
		return "plugframe_restart_for_latency";
	if (!image.plugframe_reset)
		return "plugframe_reset";
	if (!image.plugframe_set_offline)
		return "plugframe_set_offline";
	if (!image.plugframe_switch_offline)
		return "plugframe_switch_offline";
	if (!image.plugframe_set_track)
		return "plugframe_set_track";
	if (!image.plugframe_set_host)
		return "plugframe_set_host";
	if (!image.plugframe_set_host_language)
		return "plugframe_set_host_language";
	if (!image.plugframe_set_project_path)
		return "plugframe_set_project_path";
	if (!image.plugframe_tell_deferred)
		return "plugframe_tell_deferred";
	if (!image.plugframe_set_role)
		return "plugframe_set_role";
	if (!image.plugframe_process)
		return "plugframe_process";
	if (!image.plugframe_push_midi)
		return "plugframe_push_midi";
	if (!image.plugframe_start_note)
		return "plugframe_start_note";
	if (!image.plugframe_stop_note)
		return "plugframe_stop_note";
	if (!image.plugframe_output_midi)
		return "plugframe_output_midi";
	if (!image.plugframe_push_packets)
		return "plugframe_push_packets";
	if (!image.plugframe_au_midi_mappings)
		return "plugframe_au_midi_mappings";
	if (!image.plugframe_au_change_midi_mappings)
		return "plugframe_au_change_midi_mappings";
	if (!image.plugframe_au_learn_midi_mapping)
		return "plugframe_au_learn_midi_mapping";
	if (!image.plugframe_au_learned_midi_mapping)
		return "plugframe_au_learned_midi_mapping";
	if (!image.plugframe_au_take_learned)
		return "plugframe_au_take_learned";
	if (!image.plugframe_au_take_moved)
		return "plugframe_au_take_moved";
	if (!image.plugframe_output_packets)
		return "plugframe_output_packets";
	if (!image.plugframe_gain_reduction_level)
		return "plugframe_gain_reduction_level";
	if (!image.plugframe_meter_levels)
		return "plugframe_meter_levels";
	if (!image.plugframe_curve)
		return "plugframe_curve";
	if (!image.plugframe_set_curve_parameter)
		return "plugframe_set_curve_parameter";
	if (!image.plugframe_curve_values)
		return "plugframe_curve_values";
	if (!image.plugframe_equalizer_band)
		return "plugframe_equalizer_band";
	if (!image.plugframe_frequency_response)
		return "plugframe_frequency_response";
	if (!image.plugframe_latency)
		return "plugframe_latency";
	if (!image.plugframe_update_latency)
		return "plugframe_update_latency";
	if (!image.plugframe_latency_at)
		return "plugframe_latency_at";
	if (!image.plugframe_tail)
		return "plugframe_tail";
	if (!image.plugframe_tail_at)
		return "plugframe_tail_at";
	if (!image.plugframe_head_at)
		return "plugframe_head_at";
	if (!image.plugframe_update_tail)
		return "plugframe_update_tail";
	if (!image.plugframe_noise_floor)
		return "plugframe_noise_floor";
	if (!image.plugframe_take_notices)
		return "plugframe_take_notices";
	if (!image.plugframe_given_aux_name)
		return "plugframe_given_aux_name";
	if (!image.plugframe_timer_start)
		return "plugframe_timer_start";
	if (!image.plugframe_timer_stop)
		return "plugframe_timer_stop";
	if (!image.plugframe_save)
		return "plugframe_save";
	if (!image.plugframe_bytes_free)
		return "plugframe_bytes_free";
	if (!image.plugframe_restore)
		return "plugframe_restore";
	if (!image.plugframe_restore_known)
		return "plugframe_restore_known";
	if (!image.plugframe_matches_as_preset)
		return "plugframe_matches_as_preset";
	if (!image.plugframe_analysis_run)
		return "plugframe_analysis_run";
	if (!image.plugframe_analysis_begin)
		return "plugframe_analysis_begin";
	if (!image.plugframe_analysis_add)
		return "plugframe_analysis_add";
	if (!image.plugframe_analysis_end)
		return "plugframe_analysis_end";
	if (!image.plugframe_analysis_end_run)
		return "plugframe_analysis_end_run";
	if (!image.plugframe_set_preview)
		return "plugframe_set_preview";
	if (!image.plugframe_render_begin)
		return "plugframe_render_begin";
	if (!image.plugframe_render)
		return "plugframe_render";
	if (!image.plugframe_has_editor)
		return "plugframe_has_editor";
	if (!image.plugframe_editor_size)
		return "plugframe_editor_size";
	if (!image.plugframe_editor_least_size)
		return "plugframe_editor_least_size";
	if (!image.plugframe_editor_open)
		return "plugframe_editor_open";
	if (!image.plugframe_editor_set_scale)
		return "plugframe_editor_set_scale";
	if (!image.plugframe_editor_close)
		return "plugframe_editor_close";
	return nullptr;
}

extern "C" {

void plugframe_glue_abi_21()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return;
	image->plugframe_glue_abi_21();
}

uint32_t plugframe_layouts(uint32_t* layouts, uint32_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_layouts(layouts, capacity);
}

uint32_t plugframe_buses(uint32_t* inputs, uint32_t* outputs, uint32_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_buses(inputs, outputs, capacity);
}

uint32_t plugframe_shape()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_shape();
}

uint32_t plugframe_layout_channels(uint32_t layout)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_layout_channels(layout);
}

uint32_t plugframe_au_tags(uint32_t layout, uint32_t* tags, uint32_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_au_tags(layout, tags, capacity);
}

uint32_t plugframe_au_layout(const uint32_t* labels, uint32_t count, uint32_t* order)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return PF_LAYOUT_NONE;
	return image->plugframe_au_layout(labels, count, order);
}

uint32_t plugframe_aax_stem(uint32_t layout)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_aax_stem(layout);
}

uint32_t plugframe_aax_layout(uint32_t stem, uint32_t* order)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return PF_LAYOUT_NONE;
	return image->plugframe_aax_layout(stem, order);
}

bool plugframe_gain_reduction_meter()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_gain_reduction_meter();
}

bool plugframe_sidechain()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_sidechain();
}

bool plugframe_processor_per_channel()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_processor_per_channel();
}

bool plugframe_requests_transport()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_requests_transport();
}

uint32_t plugframe_aux_buses(bool input, uint32_t* layouts, uint32_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_aux_buses(input, layouts, capacity);
}

bool plugframe_aux_name(bool input, uint32_t index, char* buffer, size_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_aux_name(input, index, buffer, capacity);
}

uint32_t plugframe_midi_outputs()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_midi_outputs();
}

bool plugframe_midi_output_name(uint32_t index, char* buffer, size_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_midi_output_name(index, buffer, capacity);
}

uint32_t plugframe_meter_count()
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_meter_count();
}

bool plugframe_meter(uint32_t index, PfMeter* shown, char* buffer, size_t capacity)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return {};
	return image->plugframe_meter(index, shown, buffer, capacity);
}

uint32_t plugframe_parameter_count(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_count(guard.inner);
}

PfParameterInfo plugframe_parameter_info(const PfPlugin* plugin, uint32_t index)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_info(guard.inner, index);
}

bool plugframe_parameter_label(const PfPlugin* plugin, uint32_t index, uint32_t kind, char* buffer, size_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_label(guard.inner, index, kind, buffer, capacity);
}

uint32_t plugframe_replaced_parameter(const PfPlugin* plugin, const char* id)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_replaced_parameter(guard.inner, id);
}

uint32_t plugframe_parameter_dependents(const PfPlugin* plugin, uint32_t index, uint32_t* ids, uint32_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_dependents(guard.inner, index, ids, capacity);
}

uint32_t plugframe_overview(const PfPlugin* plugin, uint32_t* ids, uint32_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_overview(guard.inner, ids, capacity);
}

uint32_t plugframe_parameter_group(const PfPlugin* plugin, uint32_t index)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_group(guard.inner, index);
}

bool plugframe_group_name(const PfPlugin* plugin, uint32_t group, char* buffer, size_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_group_name(guard.inner, group, buffer, capacity);
}

uint32_t plugframe_aax_pages(const PfPlugin* plugin, uint32_t size, uint32_t* slots, uint32_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_aax_pages(guard.inner, size, slots, capacity);
}

uint32_t plugframe_preset_count(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_preset_count(guard.inner);
}

bool plugframe_preset_name(const PfPlugin* plugin, uint32_t index, char* buffer, size_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_preset_name(guard.inner, index, buffer, capacity);
}

bool plugframe_apply_preset(const PfPlugin* plugin, uint32_t index)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_apply_preset(guard.inner, index);
}

bool plugframe_parameter_text(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_text(guard.inner, index, value, buffer, capacity);
}

bool plugframe_parameter_text_with_unit(const PfPlugin* plugin, uint32_t index, double value, char* buffer, size_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_text_with_unit(guard.inner, index, value, buffer, capacity);
}

bool plugframe_parameter_parse(const PfPlugin* plugin, uint32_t index, const char* text, double* value)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_parse(guard.inner, index, text, value);
}

double plugframe_parameter_value(const PfPlugin* plugin, uint32_t index)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_value(guard.inner, index);
}

bool plugframe_set_parameter_at(const PfPlugin* plugin, uint32_t index, double value, uint32_t frame)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_set_parameter_at(guard.inner, index, value, frame);
}

double plugframe_parameter_normalized(const PfPlugin* plugin, uint32_t index)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_normalized(guard.inner, index);
}

double plugframe_parameter_to_normalized(const PfPlugin* plugin, uint32_t index, double value)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_to_normalized(guard.inner, index, value);
}

double plugframe_parameter_to_plain(const PfPlugin* plugin, uint32_t index, double value)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_parameter_to_plain(guard.inner, index, value);
}

bool plugframe_set_normalized(const PfPlugin* plugin, uint32_t index, double value, bool check_latency)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_set_normalized(guard.inner, index, value, check_latency);
}

void plugframe_keep_change(const PfPlugin* plugin, uint32_t index, double value, int64_t state)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_keep_change(guard.inner, index, value, state);
}

bool plugframe_take_change(const PfPlugin* plugin, uint32_t index, int64_t state, double* value)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_take_change(guard.inner, index, state, value);
}

uint32_t plugframe_layout(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_layout(guard.inner);
}

uint32_t plugframe_input_layout(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_input_layout(guard.inner);
}

uint32_t plugframe_layout_of(const PfPlugin* plugin, uint32_t channels)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_layout_of(guard.inner, channels);
}

bool plugframe_restart(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_restart(guard.inner);
}

void plugframe_reset(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_reset(guard.inner);
}

void plugframe_tell_deferred(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_tell_deferred(guard.inner);
}

bool plugframe_process(const PfPlugin* plugin, const float* const* inputs, uint32_t input_channels, float* const* outputs, uint32_t output_channels, uint32_t frames, const float* const* key, uint32_t key_channels, const float* const* const* aux_inputs, uint32_t aux_input_count, float* const* const* aux_outputs, uint32_t aux_output_count, PfTransport transport)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_process(guard.inner, inputs, input_channels, outputs, output_channels, frames, key, key_channels, aux_inputs, aux_input_count, aux_outputs, aux_output_count, transport);
}

bool plugframe_push_midi(const PfPlugin* plugin, uint32_t offset, const uint8_t* data, size_t len)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_push_midi(guard.inner, offset, data, len);
}

uint32_t plugframe_start_note(const PfPlugin* plugin, uint32_t offset, uint32_t channel, double pitch, double velocity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_start_note(guard.inner, offset, channel, pitch, velocity);
}

uint32_t plugframe_stop_note(const PfPlugin* plugin, uint32_t offset, uint32_t id)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_stop_note(guard.inner, offset, id);
}

void plugframe_output_midi(const PfPlugin* plugin, uint32_t output, PfMidiSender sender)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_output_midi(guard.inner, output, sender);
}

void plugframe_push_packets(const PfPlugin* plugin, uint32_t offset, const uint32_t* words, size_t count)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_push_packets(guard.inner, offset, words, count);
}

uint32_t plugframe_au_midi_mappings(const PfPlugin* plugin, PfMidiMapping* mappings, uint32_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_midi_mappings(guard.inner, mappings, capacity);
}

bool plugframe_au_change_midi_mappings(const PfPlugin* plugin, uint32_t how, const PfMidiMapping* mappings, size_t count)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_change_midi_mappings(guard.inner, how, mappings, count);
}

bool plugframe_au_learn_midi_mapping(const PfPlugin* plugin, const PfMidiMapping* mapping)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_learn_midi_mapping(guard.inner, mapping);
}

bool plugframe_au_learned_midi_mapping(const PfPlugin* plugin, PfMidiMapping* mapping)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_learned_midi_mapping(guard.inner, mapping);
}

bool plugframe_au_take_learned(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_take_learned(guard.inner);
}

uint32_t plugframe_au_take_moved(const PfPlugin* plugin, uint32_t* indices, uint32_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_take_moved(guard.inner, indices, capacity);
}

void plugframe_output_packets(const PfPlugin* plugin, uint32_t output, bool midi_2_0, PfPacketSender sender)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_output_packets(guard.inner, output, midi_2_0, sender);
}

float plugframe_gain_reduction_level(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_gain_reduction_level(guard.inner);
}

void plugframe_meter_levels(const PfPlugin* plugin, float* levels, uint32_t count)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_meter_levels(guard.inner, levels, count);
}

bool plugframe_curve(const PfPlugin* plugin, uint32_t kind, PfCurve* curve)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_curve(guard.inner, kind, curve);
}

void plugframe_set_curve_parameter(const PfPlugin* plugin, uint32_t index, double value)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_curve_parameter(guard.inner, index, value);
}

bool plugframe_curve_values(const PfPlugin* plugin, uint32_t kind, const float* inputs, float* values, uint32_t count)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_curve_values(guard.inner, kind, inputs, values, count);
}

bool plugframe_equalizer_band(const PfPlugin* plugin, uint32_t index, uint32_t* kind, uint32_t* state)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_equalizer_band(guard.inner, index, kind, state);
}

bool plugframe_frequency_response(const PfPlugin* plugin, PfResponseBin* bins, uint32_t count)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_frequency_response(guard.inner, bins, count);
}

uint32_t plugframe_latency(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_latency(guard.inner);
}

uint32_t plugframe_latency_at(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_latency_at(guard.inner, sample_rate, input, output);
}

int64_t plugframe_tail(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_tail(guard.inner);
}

int64_t plugframe_tail_at(const PfPlugin* plugin, double sample_rate, uint32_t layout)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_tail_at(guard.inner, sample_rate, layout);
}

uint32_t plugframe_head_at(const PfPlugin* plugin, double sample_rate, uint32_t layout)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_head_at(guard.inner, sample_rate, layout);
}

bool plugframe_update_tail(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_update_tail(guard.inner);
}

double plugframe_noise_floor(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_noise_floor(guard.inner);
}

bool plugframe_given_aux_name(const PfPlugin* plugin, bool input, uint32_t index, char* buffer, size_t capacity)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_given_aux_name(guard.inner, input, index, buffer, capacity);
}

uint32_t plugframe_restore_known(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_restore_known(guard.inner, data, len, preset);
}

bool plugframe_matches_as_preset(const PfPlugin* plugin, const uint8_t* data, size_t len)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_matches_as_preset(guard.inner, data, len);
}

void plugframe_analysis_run(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_analysis_run(guard.inner);
}

bool plugframe_analysis_begin(const PfPlugin* plugin, double sample_rate, uint32_t layout)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_analysis_begin(guard.inner, sample_rate, layout);
}

void plugframe_analysis_add(const PfPlugin* plugin, const float* const* inputs, uint32_t channels, uint32_t frames)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_analysis_add(guard.inner, inputs, channels, frames);
}

void plugframe_analysis_end(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_analysis_end(guard.inner);
}

void plugframe_analysis_end_run(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_analysis_end_run(guard.inner);
}

bool plugframe_render_begin(const PfPlugin* plugin, double sample_rate, uint32_t layout, uint32_t max_frames, uint32_t ahead, bool scan)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_render_begin(guard.inner, sample_rate, layout, max_frames, ahead, scan);
}

uint32_t plugframe_render(const PfPlugin* plugin, PfClipReader reader, float* const* outputs, uint32_t channels, bool keyed, int64_t location, uint32_t frames)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_render(guard.inner, reader, outputs, channels, keyed, location, frames);
}

bool plugframe_has_editor(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_has_editor(guard.inner);
}

PfSize plugframe_editor_size(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_editor_size(guard.inner);
}

PfSize plugframe_editor_least_size(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_editor_least_size(guard.inner);
}

#if defined(__APPLE__)
void plugframe_au_unit_gone(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	guard.image->plugframe_au_unit_gone(guard.inner);
}
#endif

#if defined(__APPLE__)
bool plugframe_au_gesture_open(const PfPlugin* plugin)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_au_gesture_open(guard.inner);
}
#endif

} // extern "C"
