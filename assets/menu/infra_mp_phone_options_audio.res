#base "bases/infra_phone.res"
#base "bases/infra_options_menu_audio_list.res"

"infra_mp_phone_options_audio.res"
{
	"options"
	{
		"ControlName"		"CINFRAOptionsMenu"
		"xpos"				"0"
		"ypos"				"64"
		"zpos"				"1"
		"wide"				"450"
		"tall"				"686"

		"shortlabels"		"1"

		"list"
		{
			"ControlName"		"CINFRAMenuItemList"
			"xpos"				"0"
			"ypos"				"0"
			"zpos"				"0"
			"wide"				"440" // 20 padding for scrollbar
			"tall"				"686"

			"button_microphone"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"Microphone"
				"labelTextShort"	"Mic"
				"command"			"cycle microphone"
				"listposition"		"5"
			}

			// The game's own list follows one place further down.
			"spacer_captions"
			{
				"listposition"		"6"
			}

			"button_captions"
			{
				"listposition"		"7"
			}

			"spacer_buttons"
			{
				"listposition"		"8"
			}

			"apply_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Apply"
				"command"			"apply"
				"listposition"		"100"
			}

			"back_button"
			{
				"ControlName"		"CINFRAOptionsMenuCycleableButton"
				"labelText"			"#GameUI_Back"
				"command"			"switchscreen scripts/screens/infra_phone_options.res"
				"listposition"		"101"
			}
		}
	}
}
