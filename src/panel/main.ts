import { installClientLog } from '../shared/client-log';
import { mount } from 'svelte';
import Panel from './Panel.svelte';
import { motionStyle } from '../shared/motion';
import { watchTheme } from '../shared/theme/theme.svelte';
import './panel.css';

document.documentElement.style.cssText += motionStyle;
installClientLog();
watchTheme();
mount(Panel, { target: document.getElementById('app')! });
