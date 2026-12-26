// The plugin's window in Pro Tools: its editor, opened in the view container's view, an NSView on macOS and an HWND on
// Windows. The editor sets its own size and asks the view container for each new one. Its sizes are logical; the view
// container's are logical on macOS and pixels on Windows, where it says the scale between them.

#pragma once

#include <optional>

#include "AAX_CEffectGUI.h"
#include "AAX_GUITypes.h"
#include "plugframe.h"

class PF_AAX_GUI : public AAX_CEffectGUI
{
public:
	static AAX_IEffectGUI* AAX_CALLBACK Create();

	PF_AAX_GUI();
	~PF_AAX_GUI() AAX_OVERRIDE;

	PF_AAX_GUI(const PF_AAX_GUI&) = delete;
	PF_AAX_GUI& operator=(const PF_AAX_GUI&) = delete;

	AAX_Result GetViewSize(AAX_Point* oViewSize) const AAX_OVERRIDE;
	/// The editor's least size by its resize limits, or the size it has where it has none.
	AAX_Result GetMinimumViewSize(AAX_Point* oMinimumViewSize) const AAX_OVERRIDE;
	/// The view moved to a screen of another scale: the editor draws at it and asks for its size again.
	AAX_Result UpdateScalingFactor(IACFUnknown* inViewContainer, float inScalingFactor) AAX_OVERRIDE;
	/// The texts the manifest gives the AudioSuite window: its buttons' labels and what a rendered clip's name ends in.
	AAX_Result GetCustomLabel(AAX_EPlugInStrings iSelector, AAX_IString* oString) const AAX_OVERRIDE;

protected:
	void CreateViewContents() AAX_OVERRIDE;
	void CreateViewContainer() AAX_OVERRIDE;
	void DeleteViewContainer() AAX_OVERRIDE;

private:
	/// Asks the view container for the size the editor asks for; returns whether the host took it.
	static bool Resize(void* context, PfSize size);
	/// Offers the host the mouse on the control of one parameter or several, as PfEditorHost says; returns whether the
	/// host took it.
	static bool Mouse(void* context, const uint32_t* indices, uint32_t count, uint32_t phase, bool secondary);

	/// Tells the host which parameter's control the pointer came onto, as PfEditorHost says, and which it left.
	static void Hover(void* context, uint32_t index);

	/// The Rust instance, from the data model; null if it does not give it.
	const PfPlugin* Plugin() const;

	/// size as the host takes it.
	AAX_Point ToPoint(PfSize size) const;

	PfEditor* mEditor;
	/// The host's pixels in a logical one: 1 on macOS, and until the view container says another.
	double mScale;
	/// The size the editor has, or is asking for, from its opening until it is closed; none otherwise.
	std::optional<PfSize> mSize;
	/// The editor's least size as it began to open, while it opens; none otherwise.
	std::optional<PfSize> mLeastSize;
	/// The parameter whose control the host was last told the pointer is on; PF_NO_PARAMETER for none.
	uint32_t mHovered;
};
