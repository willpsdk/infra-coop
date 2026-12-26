#base "bases/infra_options_menu_audio_list.res"

"infra_mp_options_audio.res"
{
	"background"
	{
		"ControlName"		"Panel"
		"xpos"				"0"
		"ypos"				"0"
		"zpos"				"-1"
		"wide"				"540"
		"tall"				"800"
		"paintBackground"	"1"
		"bgColor_override"	"70 70 70 1"
	}

	"options"
	{
		"ControlName"		"CINFRAOptionsMenu"
		"xpos"				"0"
		"ypos"				"0"
		"zpos"				"0"
		"wide"				"540"
		"tall"				"800"

		"list"
		{
			"ControlName"		"CINFRAMenuItemList"
			"xpos"				"50"
			"ypos"				"40"
			"zpos"				"0"
			"wide"				"440"
			"tall"				"640"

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
				"command"			"engine ent_fire menu_main_relay trigger"
				"listposition"		"101"
			}
		}
	}
}
