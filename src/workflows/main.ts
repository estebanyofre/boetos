import { mount } from 'svelte';
import { installClientLog } from '../shared/client-log';
import { motionStyle } from '../shared/motion';
import { watchTheme } from '../shared/theme/theme.svelte';
import App from './App.svelte';
import './workflows.css';

document.documentElement.style.cssText += motionStyle;
installClientLog();
watchTheme();
mount(App, { target: document.getElementById('app')! });
